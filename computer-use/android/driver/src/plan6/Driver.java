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
        AccessibilityNodeInfo node; int layer; Rect box; String kind, text, label, hint, id; /** Of a slider: from, to, now. */ float[] range;
        boolean edit, tap, scroll, password, checked, selected, focused, off;
        /** Same thing in the same place, whatever it says about focus. */
        String key() { return kind + '|' + (edit ? "" : text) + '|' + label + '|' + hint + '|' + id + '|' + box.flattenToString(); }
        boolean hidden;
        String all() { return kind + '|' + text + '|' + label + '|' + hint + '|' + id + '|' + box.flattenToString() + '|' + checked + selected + off + (range == null ? "" : "|" + range[2]); }
    }
    static final class Screen {
        int number; String app = ""; boolean keyboard, cut, locked; int keyboardTop = Integer.MAX_VALUE; List<Item> items = new ArrayList<>(); List<Object[]> windows = new ArrayList<>();
        /** Short messages that hold it. */ Set<String> mute = new HashSet<>();
        /** Web pages that a person sees and that say nothing to us. Browsers sometimes leave one like that. */ List<Rect> unread = new ArrayList<>();
        /** All words, for the guard. */
        List<Guard.Piece> pieces(List<String> said) {
            List<Guard.Piece> l = new ArrayList<>(); for (int k = 0; k < items.size(); k++) { Item i = items.get(k); l.add(new Guard.Piece(k, i.text, i.edit, i.edit ? i.kind + '|' + i.label + '|' + i.hint + '|' + i.id : i.kind.equals("WebView") && !i.text.isEmpty() ? Guard.TITLE : "")); for (String t : new String[]{i.label, i.hint}) if (!t.isEmpty()) l.add(new Guard.Piece(k, t, false, "")); }
            for (int k = 0; k < said.size(); k++) l.add(new Guard.Piece(-1 - k, said.get(k), false, "")); return l;
        }
        String print() { StringBuilder b = new StringBuilder(app).append(locked); for (Item i : items) b.append('\n').append(i.all()); return b.toString(); }
    }
    static final class Refused extends Exception { final String code; Refused(String code, String why) { super(why); this.code = code; } }

    final UiAutomation ui;
    final Point size = new Point();
    Screen last; Guard guard = new Guard(); private Guard.Stops stops = new Guard.Stops(null), risks = new Guard.Stops(null); private PrintStream told = System.out; /** plan6 says here that it has stored what has to stay hidden. */ private final java.util.concurrent.BlockingQueue<String> kept = new java.util.concurrent.LinkedBlockingQueue<>();
    int counter;
    
    Driver() {
        HandlerThread t = new HandlerThread("ui"); t.start();
        ui = new UiAutomation(t.getLooper(), new UiAutomationConnection());
        ui.connect();
        AccessibilityServiceInfo i = ui.getServiceInfo();
        i.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
        ui.setServiceInfo(i); ui.setOnAccessibilityEventListener(this::event);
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
            swept(); Driver d = new Driver(); d.told = out; long wait = 0; new Thread(Camera::start, "camera").start();
            // Android hands over the windows a moment after connecting, and some apps (Instagram) only then prepare their texts.
            for (long end = SystemClock.uptimeMillis() + 3000; d.look().items.isEmpty() && SystemClock.uptimeMillis() < end; ) Thread.sleep(100);
            out.println(new JSONObject().put("ready", true).put("protocol", 1).put("hides", 6).put("eyes", true).put("android", android.os.Build.VERSION.SDK_INT).put("model", android.os.Build.MODEL).put("id", name()));
            // Whoever watches gets pictures also while something else is being done, so those questions do not wait in the same row.
            java.util.concurrent.BlockingQueue<String> row = new java.util.concurrent.LinkedBlockingQueue<>(), peeks = new java.util.concurrent.LinkedBlockingQueue<>(); String over = "";
            new Thread(() -> { try { BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8)); for (String l; (l = in.readLine()) != null; ) if (!l.trim().isEmpty()) (l.contains("\"peek\":") ? peeks : l.startsWith("{\"kept\":") ? d.kept : row).add(l); } catch (java.io.IOException e) { System.err.println("could not read: " + e); } row.add(over); }, "read").start();
            Thread eyes = new Thread(() -> d.peek(peeks, out), "eyes"); eyes.setDaemon(true); eyes.start();
            while (true) {
                // Nobody asks for some seconds: what the last step brings up late is found all the same.
                long due = d.guard.due(); String line = due < 0 ? row.take() : row.poll(Math.max(due, wait), java.util.concurrent.TimeUnit.MILLISECONDS);
                if (line == null) { try { d.look(); wait = 0; } catch (Throwable e) { wait = 1000; } d.news(); continue; } if (line.isEmpty()) break;
                Object id = null; JSONObject r;
                try { JSONObject q = new JSONObject(line); id = q.opt("id"); r = d.handle(q); }
                catch (Refused e) { r = new JSONObject().put("error", e.code).put("why", e.getMessage()); if (d.last != null) r.put("screen", d.json(d.last)); }
                catch (Throwable e) { r = new JSONObject().put("error", "failed").put("why", String.valueOf(e)); }
                d.news(); say(out, r.put("id", id == null ? JSONObject.NULL : id));
            }
            d.lift(); Camera.clear(); Mic.shut(); SystemClock.sleep(100); // never leave a finger on the screen, or something of the owner's in front of the camera
        } catch (Throwable e) {
            code = 1;
            try { out.println(new JSONObject().put("error", "start").put("why", String.valueOf(e))); } catch (JSONException x) { }
        }
        out.flush(); System.exit(code);
    }

    /** What this phone is called for good, however it is connected. Empty when Android does not say. */
    static String name() { try { String n = run("settings", "get", "secure", "android_id").trim(); return n.matches("[0-9a-f]{8,}") ? n : ""; } catch (Exception e) { return ""; } }
    /** What the next driver has to know, before anything else is said or done. */
    void news() throws JSONException { if (guard.news) say(told, new JSONObject().put("marks", guard.save())); }
    static void say(PrintStream out, JSONObject r) { synchronized (out) { out.println(r); out.flush(); } }
    /** The whole screen for a person who watches. "same" when nothing changed since the last one. */
    void peek(java.util.concurrent.BlockingQueue<String> asked, PrintStream out) {
        Bitmap had = null;
        while (true) try {
            JSONObject q = new JSONObject(asked.take()), r = new JSONObject().put("peek", q.getInt("peek"));
            try {
                Bitmap b = ui.takeScreenshot(); if (b == null) throw new Refused("no_screenshot", "Android gave no screenshot; the app may block them"); Bitmap now = b.copy(Bitmap.Config.ARGB_8888, false); b.recycle();
                boolean same = had != null && !q.optBoolean("fresh") && now.sameAs(had); if (had != null) had.recycle(); had = now;
                if (same) r.put("same", true); else { r.put("size", new JSONArray(Arrays.asList(now.getWidth(), now.getHeight()))); jpeg(r, now, 1280); }
            } catch (Refused e) { r.put("error", e.code).put("why", e.getMessage()); } catch (RuntimeException e) { r.put("error", "failed").put("why", String.valueOf(e)); }
            say(out, r);
        } catch (InterruptedException | JSONException e) { System.err.println("no picture: " + e); }
    }

    /** What was lent to an agent that broke off without a chance to tidy up. A goal may still go on over a new connection, so only old ones. */
    static void swept() { java.io.File[] l = new java.io.File("/data/local/tmp").listFiles(); if (l != null) for (java.io.File f : l) { String n = f.getName(); long old = System.currentTimeMillis() - f.lastModified(); if ((n.startsWith("plan6-lent-sound.") || n.startsWith("plan6-lent-tape.") || n.equals(".plan6-part")) && old > 600_000 || n.startsWith("plan6-lent-camera.") && old > 86_400_000) f.delete(); } }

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
            case "text": { Item i = item(q); if (i.password) throw new Refused("password", "passwords are never read"); if (i.hidden) throw new Refused("theirs", "it is hidden"); return new JSONObject().put("text", str(i.node.getText())); }
            case "listen": if (q.has("i")) return hear(q); return Ear.listen(Math.max(500, Math.min(20000, q.optInt("ms", 10000))), true);
            case "camera": return new JSONObject().put("ms", Camera.show(q.has("file") ? q.getString("file") : null));
            case "film": return film(Math.max(500, Math.min(20000, q.optInt("ms", 3000))), Math.max(300, q.optInt("every", 1000)));
            // The recording runs on while other things are done. It never outlives its `ms`.
            case "tape": if (q.optBoolean("drop")) Tape.drop(); else if (q.optBoolean("stop")) return Tape.stop(); else Tape.start((int) Math.ceil(q.optInt("ms", 30000) / 1000.0), this::noticed); return new JSONObject().put("ok", true);
            case "act": return act(q);
            case "notices": return notices(q);
            case "quick": return quick(q);
            case "follow": return follow(q);
            case "clip": return clip(q);
            // Someone else had the phone, so what we copied before counts no longer.
            case "stops": { List<String> w = strings(q, "words"), r = strings(q, "risky"), h = strings(q, "harmless"); stops = new Guard.Stops(w); risks = new Guard.Stops(r, h); return new JSONObject().put("ok", true); }
            case "whose": guard.own = q.getBoolean("own"); return new JSONObject().put("ok", true);
            case "forget": copied = 0; guard.over(); Tape.away(); return new JSONObject().put("ok", true);
            // They saw what they had copied and allowed it.
            // After a break, for a driver that knows nothing of the steps before.
            // The first command of plan6: what the driver before this one had hidden, and the key to know it by.
            case "marks": try { guard = Guard.load(q.getString("key"), q.isNull("marks") ? null : q.getJSONObject("marks")); if (guard.asks()) know(); return new JSONObject().put("ok", true); } catch (JSONException e) { throw new Refused("bad_marks", "what was hidden before cannot be read"); }
            // For the owner only, in a question: what is hidden although nobody knows whether it is theirs. And what they said to it.
            case "unsure": { look(); List<String> l = unsure(), k = new ArrayList<>(); for (String t : l) k.add(Guard.hex(List.of(guard.hash(t)))); return new JSONObject().put("texts", new JSONArray(l)).put("keys", new JSONArray(k)).put("long", tooLong).put("ids", Guard.hex(guard.doubtful)); }
            case "settle": { boolean yes = q.getBoolean("yes"); Set<Long> ids, texts; try { ids = new HashSet<>(Guard.numbers(q.getString("ids"))); texts = new HashSet<>(yes ? Guard.numbers(q.getString("texts")) : List.of()); } catch (RuntimeException e) { throw new Refused("bad_request", "settle needs `ids`, and a yes `texts`"); } guard.settle(ids, yes, texts); look(); return new JSONObject().put("ok", true); }
            case "lend": { long n = stamp(); if (n <= 0 || n != q.optLong("number", -1)) throw new Refused("not_yours", "something else was copied meanwhile"); know(); if (stamp() != n) throw new Refused("not_yours", "something else was copied meanwhile"); guard.lend(); look(); return new JSONObject().put("ok", true); }
            case "apps": return new JSONObject().put("apps", new JSONArray(apps()));
            case "hand": hand(q); return new JSONObject().put("ok", true);
            default: throw new Refused("bad_request", "unknown cmd");
        }
    }
    JSONObject reply(JSONObject q) throws Exception {
        JSONObject r = new JSONObject().put("screen", json(last));
        if (q.optBoolean("shot")) shot(r, Math.max(320, Math.min(4096, q.optInt("most", 1280))), !q.optBoolean("whole"));
        return r;
    }

    // ---- a person's hands: raw touches and keys, for a takeover ----
    long down = 0; Point finger = new Point();
    void hand(JSONObject q) throws Exception {
        String kind = q.getString("kind"); long now = SystemClock.uptimeMillis(); copied = 0; if (guard.open()) { look(); guard.free(); } Tape.away();
        switch (kind) {
            case "down": lift(); point(q); down = press(finger); break;
            case "move": if (down != 0) { point(q); send(motion(down, now, MotionEvent.ACTION_MOVE, finger.x, finger.y)); } break;
            case "up": if (down != 0) { point(q); lift(); } break;
            case "key": { String k = q.getString("key"); if (k.matches("ctrl_[acvxz]")) combo(KeyEvent.keyCodeFromString("KEYCODE_" + k.substring(5).toUpperCase(Locale.ROOT))); else { int c = handKey(k); long t = SystemClock.uptimeMillis(); row(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, c, 0), new KeyEvent(t, t, KeyEvent.ACTION_UP, c, 0)); } wrote = SystemClock.uptimeMillis(); break; }
            case "text": write(q.getString("text")); break;
            default: throw new Refused("bad_request", "unknown kind");
        }
    }
    void point(JSONObject q) throws Exception { finger = point(q, null); }
    void lift() throws Refused { if (down == 0) return; long d = down; down = 0; boolean up = false; try { send(motion(d, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, finger.x, finger.y)); up = true; } finally { if (!up) cancel(d, finger); } }
    /** Ctrl with a letter: select all, copy, paste, cut, undo. */
    void combo(int c) throws Exception {
        int m = KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON; long t = SystemClock.uptimeMillis();
        row(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_CTRL_LEFT, 0, m), new KeyEvent(t, t, KeyEvent.ACTION_DOWN, c, 0, m), new KeyEvent(t, t, KeyEvent.ACTION_UP, c, 0, m), new KeyEvent(t, t, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_CTRL_LEFT, 0));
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
    long wrote = 0;
    /** Types where the cursor is, also in password boxes. The text never appears in an answer or an error. */
    void write(String t) throws Exception {
        KeyEvent[] keys = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD).getEvents(t.toCharArray());
        if (keys != null) {
            // Android throws away keys that waited 10 seconds, and an app may take only one per picture. So a few at a time, each as new as it is.
            int done = 0; List<KeyEvent> some = new ArrayList<>(); Set<Integer> held = new HashSet<>(); int n = 0;
            for (int k = 0; k < keys.length; k++) {
                KeyEvent e = keys[k]; some.add(e); if (e.getAction() == KeyEvent.ACTION_DOWN) held.add(e.getKeyCode()); else { held.remove(e.getKeyCode()); if (!KeyEvent.isModifierKey(e.getKeyCode())) n++; } if (k < keys.length - 1 && (n < 10 || !held.isEmpty())) continue;
                long now = SystemClock.uptimeMillis(); KeyEvent[] l = new KeyEvent[some.size()]; for (int j = 0; j < l.length; j++) l[j] = KeyEvent.changeTimeRepeat(some.get(j), now, 0);
                try { row(l); } catch (Refused x) { throw new Refused("part_typed", Math.max(1, t.length() - done) + " letters may be missing"); } done += n; n = 0; some.clear();
            }
            wrote = SystemClock.uptimeMillis(); return;
        }
        // Signs that no keyboard has, such as emoji. The whole text is written anew then, so it has to be known with what was typed just before.
        if (SystemClock.uptimeMillis() - wrote < 1500) { String was = null; for (int k = 0, same = 0; k < 12 && same < 3; k++) { SystemClock.sleep(120); fresh(); AccessibilityNodeInfo x = typing(ui.getRootInActiveWindow(), 0); String is = x == null ? "" : str(x.getText()) + x.getTextSelectionStart(); same = is.equals(was) ? same + 1 : 0; was = is; } }
        fresh(); AccessibilityNodeInfo root = ui.getRootInActiveWindow(), n = typing(root, 0);
        if (n == null) throw new Refused("not_editable", "no text box is selected");
        if (n.isPassword()) throw new Refused("password", "a password box takes only ordinary letters, digits and signs here");
        String had = n.isShowingHintText() ? "" : str(n.getText()); int a = n.getTextSelectionStart(), b = n.getTextSelectionEnd();
        if (a < 0 || b < 0 || a > had.length() || b > had.length()) a = b = had.length(); if (a > b) { int c = a; a = b; b = c; }
        Bundle v = new Bundle(); v.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, had.substring(0, a) + t + had.substring(b));
        if (!n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, v)) throw new Refused("not_editable", "the text box did not take the text");
        // A browser says yes at once and does it later. A letter typed meanwhile would come before it, and then the cursor jumps away from that letter. So wait for the text, and then for the cursor.
        String now = v.getCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE).toString(); int to = a + t.length(); long end = SystemClock.uptimeMillis() + 1500;
        // Some boxes change what they are given and never hold just this.
        while (n.refresh() && !str(n.getText()).equals(now) && SystemClock.uptimeMillis() < end) { SystemClock.sleep(25); fresh(); }
        if (n.getTextSelectionStart() == to && n.getTextSelectionEnd() == to) return;
        Bundle s = new Bundle(); s.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, to); s.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, to); if (!n.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, s)) return;
        do { SystemClock.sleep(25); fresh(); } while (n.refresh() && (n.getTextSelectionStart() != to || n.getTextSelectionEnd() != to) && SystemClock.uptimeMillis() < end);
    }

    // ---- reading ----
    /** Android caches what it read; always ask the apps again. */
    void fresh() { AccessibilityInteractionClient.getInstance().clearCache(ui.getConnectionId()); }

    List<String> said(String app) { List<String> l = new ArrayList<>(); synchronized (brief) { for (String[] b : brief) if (b[0].equals(app)) l.add(b[1]); } return l; }
    /** Has the guard know what was copied last, if it is not from us. Read again only after another copy. */
    void know() { long n = stamp(); if (n > 0 && n == copied) { guard.theirs(n, null); return; } if (!guard.unknown(n)) return; String t = null; try { t = clerk("all").getString("text"); } catch (Exception e) { } guard.theirs(n, t); if (t != null && n > 0 && stamp() == n) guard.named(n); }
    /** Takes back what a step of ours pasted, if that is certain to change nothing else: only in text boxes whose text before is known. True when they hold that again. A box that a person changed meanwhile is left alone. */
    boolean undo(Screen was) throws Exception {
        if (!last.app.equals(was.app)) return false; List<Item> bad = new ArrayList<>(), old = new ArrayList<>();
        for (Item i : last.items) if (i.hidden && i.edit) { Item o = null; int n = 0; for (Item x : was.items) if (x.edit && !x.password && spot(x).equals(spot(i))) { o = x; n++; } if (n != 1) return false;
            // One that holds the same as before was not changed by the step: whatever undo takes back there is the person's own.
            if (!i.text.equals(o.text)) { bad.add(i); old.add(o); } }
        if (bad.isEmpty()) return false;
        fresh(); List<String> held = new ArrayList<>(), before = new ArrayList<>(); for (int k = 0; k < bad.size(); k++) { held.add(holds(bad.get(k))); before.add(old.get(k).text); } List<int[]> put = guard.put(before, held); if (put == null) return false;
        // In a longer text only what was put in is taken out, where that works: bold words and pictures stay. Not where it took the place of other words, which would then be missing.
        for (int k = 0; k < bad.size(); k++) if (bad.get(k).node.isMultiLine() && bad.get(k).node.isFocused() && !before.get(k).isEmpty() && held.get(k).length() == before.get(k).length() + put.get(k)[1]) cut(bad.get(k), held.get(k), before.get(k), put.get(k));
        // Some apps take a space away with it. Undo would bring back what was put in, so the old text is written again. Any other change, also of a sign or a capital, is from a person.
        boolean keys = false; fresh(); for (int k = 0; k < bad.size(); k++) if (!holds(bad.get(k)).equals(before.get(k)) && spaced(holds(bad.get(k)), before.get(k))) { write(bad.get(k), before.get(k)); keys = true; }
        if (!keys && bad.size() == 1 && bad.get(0).node.isFocused() && !back(bad, old)) { if (!holds(bad.get(0)).equals(held.get(0))) return false; keys = true; combo(KeyEvent.KEYCODE_Z); for (int k = 0; k < 8 && !back(bad, old); k++) SystemClock.sleep(60); }
        // Undo can take more than it should, or nothing. A text with something new in it is from a person.
        if (!back(bad, old)) { for (int k = 0; k < bad.size(); k++) { String n = holds(bad.get(k)), o = before.get(k); if (!n.equals(held.get(k)) && !n.equals(o) && !(keys && (spaced(n, o) || less(n, o)))) return false; write(bad.get(k), before.get(k)); } for (int k = 0; k < 8 && !back(bad, old); k++) SystemClock.sleep(60); }
        boolean ok = back(bad, old); settle(1500); for (Item i : last.items) if (i.hidden) { boolean had = false; for (Item o : was.items) had |= !o.hidden && (o.kind + o.text + o.label + o.hint).equals(i.kind + i.text + i.label + i.hint); ok &= had; } if (ok && last.mute.isEmpty()) { guard.undone(); look(); return true; } return false;
    }
    /** They differ only in their spaces and line ends. */
    static boolean spaced(String a, String b) { return a.replaceAll("\\s", "").equals(b.replaceAll("\\s", "")); }
    /** It is the old text with one piece missing. */
    static boolean less(String now, String old) { int most = Math.min(old.length(), now.length()), from = 0, end = 0; while (from < most && old.charAt(from) == now.charAt(from)) from++; while (end < most && old.charAt(old.length() - 1 - end) == now.charAt(now.length() - 1 - end)) end++; return from + end >= now.length(); }
    static void write(Item i, String t) { Bundle b = new Bundle(); b.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, t); i.node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, b); }
    static String spot(Item i) { return i.kind + '|' + i.label + '|' + i.hint + '|' + i.id; }
    /** Whether one of these text boxes, which it was put into, does not have all of what it held before. */
    boolean lost(List<Item> held, Screen was) {
        for (Item i : held) {
            boolean had = false, all = false; for (Item o : was.items) if (o.edit && !o.password && spot(o).equals(spot(i))) { String a = o.text, b = holds(i); int most = Math.min(a.length(), b.length()), from = 0, end = 0; while (from < most && a.charAt(from) == b.charAt(from)) from++; while (end < most && a.charAt(a.length() - 1 - end) == b.charAt(b.length() - 1 - end)) end++; had = true; all |= from + end >= a.length(); }
            if (had && !all) return true;
        }
        return false;
    }
    /** Marks what was put in and deletes it. */
    void cut(Item i, String now, String old, int[] put) throws Exception {
        Bundle b = new Bundle(); b.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, put[0]); b.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, put[0] + put[1]); if (!holds(i).equals(now) || !i.node.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, b)) return;
        for (int k = 0; k < 6; k++) { i.node.refresh(); if (i.node.getTextSelectionStart() == put[0] && i.node.getTextSelectionEnd() == put[0] + put[1]) break; if (k == 5) return; SystemClock.sleep(50); }
        long t = SystemClock.uptimeMillis(); row(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL, 0), new KeyEvent(t, t, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL, 0)); for (int k = 0; k < 8 && !holds(i).equals(old); k++) SystemClock.sleep(60);
    }
    boolean back(List<Item> bad, List<Item> old) { fresh(); for (int k = 0; k < bad.size(); k++) { if (!holds(bad.get(k)).equals(old.get(k).text)) return false; } return true; }
    String holds(Item i) { AccessibilityNodeInfo n = i.node; n.refresh(); return n.isShowingHintText() ? "" : str(n.getText()); }
    Screen look() {
        Screen s = scan(); List<String> said = said(s.app); guard.unread = !s.unread.isEmpty(); for (int k : guard.look(s.pieces(said), s.app)) if (k >= 0) s.items.get(k).hidden = true; else s.mute.add(said.get(-1 - k)); if (guard.came) Tape.away();
        s.number = last != null && last.print().equals(s.print()) ? last.number : ++counter; return last = s; }
    Screen scan() {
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
        return s;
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
        AccessibilityNodeInfo.RangeInfo g = n.getRangeInfo(); if (g != null && g.getMax() > g.getMin() && !i.kind.equals("ProgressBar")) i.range = new float[]{g.getMin(), g.getMax(), g.getCurrent()};
        if (i.kind.equals("NumberPicker")) i.hint = "wheel, now at " + wheel(n);
        boolean named = !i.text.isEmpty() || !i.label.isEmpty() || !i.hint.isEmpty();
        if (i.tap && !i.edit && !named) { StringBuilder b = new StringBuilder(); inner(n, b, 0); i.label = b.toString(); }
        if (!i.box.isEmpty() && (named || i.edit || i.tap || i.scroll || i.range != null)) s.items.add(i);
        if (i.kind.equals("WebView") && n.getChildCount() == 0 && !i.box.isEmpty()) s.unread.add(i.box);
        if (i.kind.equals("NumberPicker")) return; // the values before and after are not buttons for anyone to press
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

    /** How many elements the last `unsure` left out. */ int tooLong;
    /** What is hidden only by a guess, for the owner. Never a password. An element with a text that is too long to show stays hidden whatever they say, so it is only counted. */
    List<String> unsure() {
        tooLong = 0; Set<String> out = new LinkedHashSet<>(); List<List<String>> places = new ArrayList<>(); boolean said = false; if (last != null) for (int k : guard.doubt) {
            if (k < 0) said = true; else { Item i = last.items.get(k); if (!i.password) places.add(Arrays.asList(i.text, i.label, i.hint)); }
        }
        if (said) for (String t : last.mute) places.add(List.of(t));
        for (List<String> l : places) { boolean far = false; for (String t : l) far |= t.codePointCount(0, t.length()) > 10_000; if (far) tooLong++; else out.addAll(l); }
        out.remove(""); return new ArrayList<>(out);
    }
    /** Why only the owner may deal with what is hidden: only that, never the words. */
    private static List<String> strings(JSONObject q, String k) throws Exception { JSONArray w = q.optJSONArray(k); if (w == null) throw new Refused("bad_request", "stops needs `" + k + "`"); List<String> l = new ArrayList<>(); for (int n = 0; n < w.length(); n++) { if (!(w.get(n) instanceof String)) throw new Refused("bad_request", "stops needs `" + k + "`"); l.add(w.getString(n)); } return l; }
    /** Something hidden may say that a button beside it sends, pays or deletes. */
    boolean risky(Screen s) { for (Item i : s.items) if (i.hidden && (risks.at(i.text) || risks.at(i.label) || risks.at(i.hint))) return true; return false; }
    String stop(Screen s) { String r = null; for (Item i : s.items) if (i.hidden) { if (i.password) return "password"; if (stops.at(i.text) || stops.at(i.label) || stops.at(i.hint)) r = "check"; } return r; }
    JSONObject json(Screen s) throws JSONException {
        JSONArray a = new JSONArray();
        for (int k = 0; k < s.items.size(); k++) {
            Item i = s.items.get(k);
            JSONObject o = new JSONObject().put("i", k + 1).put("kind", i.kind).put("box", new JSONArray(Arrays.asList(i.box.left, i.box.top, i.box.right, i.box.bottom)));
            if (i.hidden) { a.put(o.put("text", Guard.HIDDEN)); flag(o, "edit", i.edit); flag(o, "tap", i.tap); continue; }
            put(o, "text", i.text); put(o, "label", i.label); put(o, "hint", i.hint); put(o, "ref", i.id);
            if (i.text.length() > CUT) o.put("length", i.text.length());
            flag(o, "edit", i.edit); flag(o, "tap", i.tap); flag(o, "scroll", i.scroll); flag(o, "password", i.password);
            flag(o, "checked", i.checked); flag(o, "selected", i.selected); flag(o, "focused", i.focused); flag(o, "off", i.off);
            if (i.range != null) o.put("range", new JSONArray(Arrays.asList((double) i.range[0], (double) i.range[1], (double) i.range[2])));
            a.put(o);
        }
        JSONArray said = new JSONArray(); for (String t : said(s.app)) if (!s.mute.contains(t)) said.put(t);
        JSONObject r = new JSONObject(); if (guard.came) r.put("theirs", true); else if (!unsure().isEmpty()) r.put("unsure", true); String stop = stop(s); if (stop != null) r.put("stop", stop); if (risky(s)) r.put("risky", true); return r.put("said", said).put("number", s.number).put("app", s.app).put("keyboard", s.keyboard).put("cut", s.cut).put("locked", s.locked)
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
        for (int k = 0; k * every < ms; k++) { SystemClock.sleep(Math.max(0, begin + (long) k * every - SystemClock.uptimeMillis())); if (guard.open()) look(); JSONObject o = new JSONObject(); shot(o, 800, true); all.put(o); }
        JSONObject r = new JSONObject().put("shots", all);
        try { r.put("sound", sound.get(ms + 15000L, java.util.concurrent.TimeUnit.MILLISECONDS)); } catch (java.util.concurrent.ExecutionException e) { r.put("no_sound", String.valueOf(e.getCause().getMessage())); }
        return r;
    }
    /** The keyboard and Android's own message about it can show what the person copied. Only a person gets to see that. */
    void hide(List<Rect> l) { for (AccessibilityWindowInfo w : ui.getWindows()) if (w.getType() == AccessibilityWindowInfo.TYPE_INPUT_METHOD || w.getType() == AccessibilityWindowInfo.TYPE_SYSTEM && card(w.getRoot(), 0)) { Rect b = new Rect(); w.getBoundsInScreen(b); l.add(b); } if (last != null) for (Item i : last.items) if (i.hidden) l.add(i.box); if (last != null && guard.may()) l.addAll(last.unread); }
    /** Android 13 and later tell in a small window what was copied. For some seconds it covers what comes next. This closes it after a step of ours. */
    boolean tidy() throws Exception {
        if (android.os.Build.VERSION.SDK_INT < 33 || copied == 0) return false;
        for (AccessibilityWindowInfo w : ui.getWindows()) {
            AccessibilityNodeInfo r = w.getType() == AccessibilityWindowInfo.TYPE_SYSTEM ? w.getRoot() : null; if (r == null || !card(r, 0) || stamp() != copied) continue;
            for (AccessibilityNodeInfo b : r.findAccessibilityNodeInfosByViewId("com.android.systemui:id/dismiss_button")) if (b.performAction(AccessibilityNodeInfo.ACTION_CLICK)) { gone(); return true; }
            // Android 17 has no button for it. It is swiped away.
            for (AccessibilityNodeInfo b : r.findAccessibilityNodeInfosByViewId("com.android.systemui:id/clipboard_preview")) { Rect c = new Rect(); b.getBoundsInScreen(c); if (c.isEmpty() || !b.isVisibleToUser()) continue; touch(new Point(c.centerX(), c.centerY()), new Point(size.x - 20, c.centerY()), 150); gone(); return true; }
        }
        return false;
    }
    void gone() throws Exception { for (int k = 0; k < 20; k++) { boolean there = false; for (AccessibilityWindowInfo w : ui.getWindows()) there |= w.getType() == AccessibilityWindowInfo.TYPE_SYSTEM && card(w.getRoot(), 0); if (!there) break; Thread.sleep(50); } Thread.sleep(350); }
    /** The window leaves the list a moment before it has faded from the picture. It shows for some seconds after someone copied. */
    void faded() throws Exception { if (android.os.Build.VERSION.SDK_INT < 33) return; long at = stamp(); if (at > 0 && at != copied && Math.abs(System.currentTimeMillis() - at) < 12000) Thread.sleep(350); }
    /** A notification lies over the app, or the shade is open. What it says is for the owner only. */
    boolean noticed() { for (AccessibilityWindowInfo w : ui.getWindows()) if (w.getType() == AccessibilityWindowInfo.TYPE_SYSTEM && row(w.getRoot(), 0)) return true; return false; }
    private static boolean row(AccessibilityNodeInfo n, int depth) { if (n == null || depth > 8) return false; String id = str(n.getViewIdResourceName()); if (n.isVisibleToUser() && (id.endsWith("/expandableNotificationRow") || id.endsWith("/status_bar_latest_event_content"))) return true; for (int k = 0; k < n.getChildCount(); k++) if (row(n.getChild(k), depth + 1)) return true; return false; }
    static boolean card(AccessibilityNodeInfo n, int depth) { if (n == null || depth > 6) return false; if (str(n.getViewIdResourceName()).toLowerCase(Locale.ROOT).contains("clipboard")) return true; for (int k = 0; k < n.getChildCount(); k++) if (card(n.getChild(k), depth + 1)) return true; return false; }
    void shot(JSONObject r, float most, boolean agent) throws Exception {
        List<Rect> hidden = new ArrayList<>(); if (agent) { tidy(); hide(hidden); if (hidden.isEmpty()) faded(); } Bitmap b = ui.takeScreenshot(); if (agent) hide(hidden);
        if (b == null) throw new Refused("no_screenshot", "Android gave no screenshot; the app may block them");
        Bitmap c = b.copy(Bitmap.Config.ARGB_8888, true); b.recycle(); if (!hidden.isEmpty()) { android.graphics.Canvas v = new android.graphics.Canvas(c); android.graphics.Paint p = new android.graphics.Paint(); p.setColor(0xff808080); for (Rect h : hidden) v.drawRect(h, p); }
        jpeg(r, c, most); c.recycle();
    }
    static void jpeg(JSONObject r, Bitmap b, float most) throws JSONException {
        Bitmap c = b; float f = Math.min(1f, most / Math.max(c.getWidth(), c.getHeight()));
        if (f < 1) c = Bitmap.createScaledBitmap(c, Math.round(c.getWidth() * f), Math.round(c.getHeight() * f), true);
        ByteArrayOutputStream o = new ByteArrayOutputStream(); c.compress(Bitmap.CompressFormat.JPEG, 80, o);
        r.put("shot", Base64.encodeToString(o.toByteArray(), Base64.NO_WRAP)).put("shot_size", new JSONArray(Arrays.asList(c.getWidth(), c.getHeight()))); if (c != b) c.recycle();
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

    /** So little of a button can be seen that a browser gives the touch to a bigger one beside it. */
    boolean sliver(Item i) { return i.tap && !i.edit && Math.min(i.box.width(), i.box.height()) < Math.min(size.x, size.y) / 30; }
    /** Brings it into view, as a person would. It has to be the very same button then, with the same words. */
    Item shown(Item w) throws Refused {
        String app = last.app; if (!w.node.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.getId())) return w;
        settle(1500); if (last.app.equals(app)) for (Item i : last.items) if (i.node.equals(w.node) && i.kind.equals(w.kind) && i.text.equals(w.text) && i.label.equals(w.label)) return i;
        throw new Refused("old_screen", "that element moved or is gone");
    }
    JSONObject act(JSONObject q) throws Exception {
        String kind = q.getString("kind");
        if (last == null || q.optInt("screen", -1) != last.number) throw new Refused("old_screen", "the screen has changed since it was read");
        Item want = q.has("i") ? item(q) : null; Screen before = last; int number = last.number;
        tidy(); look();
        // `exact` is for approved actions: nothing at all may have changed. Otherwise only the target has to be where it was.
        if (q.optBoolean("exact") && last.number != number) throw new Refused("old_screen", "the screen has changed since it was approved");
        if (!last.app.equals(before.app)) throw new Refused("old_screen", "another app came to the front");
        synchronized (brief) { brief.clear(); }
        if (want != null) { Item now = null; for (Item i : last.items) if (i.layer == want.layer && i.key().equals(want.key())) { now = i; break; }
            if (now == null) throw new Refused("old_screen", "that element moved or is gone"); want = now; }
        if (want != null && kind.equals("tap") && sliver(want)) want = shown(want);
        number = last.number;
        // The keyboard may offer what the person copied, and one touch would type it.
        if (want == null && q.has("x") && last.keyboard && q.getInt("y") >= last.keyboardTop) throw new Refused("covered", "the keyboard is at that point; hide_keyboard first");
        boolean copies = kind.equals("tap") || kind.equals("long") || kind.equals("double") || kind.equals("key"); long held = copies ? stamp() : -1; String front = last.app;
        // A step that pastes was allowed for one thing that was copied, and for no other.
        if (q.has("paste") && (held < 0 || held != q.optLong("paste", -2))) throw new Refused("not_yours", "something else was copied meanwhile");
        // Any touch or key can paste, whatever its button says.
        boolean came = guard.came; if (copies || kind.equals("drag")) know(); if ((copies || kind.equals("drag")) && !q.has("paste")) { guard.before(last.pieces(said(last.app)), last.app); say(told, new JSONObject().put("marks", guard.save()).put("wait", true)); if (kept.poll(20, java.util.concurrent.TimeUnit.SECONDS) == null) throw new Refused("not_kept", "plan6 did not store what has to stay hidden, so nothing was done"); } else guard.other(); Screen then = last;
        if (kind.equals("type") || kind.equals("share")) guard.wrote(q.getString("text")); if (kind.equals("link")) guard.wrote(q.getString("url"));
        Boolean typed = null; JSONObject said = null;
        switch (kind) {
            case "tap": case "long": {
                Point p = point(q, want); if (want != null) try { uncovered(want, p); } catch (Refused e) { if (!unbar(want, p)) throw e; uncovered(want, p); }
                // Still only a sliver: a touch could reach the bigger one beside it, so the button itself is told. Android 16's browser does nothing then, which is better than the wrong button.
                if (want != null && kind.equals("tap") && sliver(want) && want.node.performAction(AccessibilityNodeInfo.ACTION_CLICK)) break;
                touch(p, p, kind.equals("long") ? 800 : 60); break; }
            case "record": { if (want == null) throw new Refused("bad_request", "record needs an element"); Point p = point(q, want); uncovered(want, p); said = record(p, q.optString("file"), q.optBoolean("hold")); break; }
            case "type": typed = type(want, q.getString("text")); break;
            case "scroll": {
                Rect r = want != null ? want.box : new Rect(0, size.y / 5, size.x, size.y * 4 / 5); String d = q.getString("dir");
                int dx = r.width() * 3 / 10, dy = r.height() * 3 / 10, x = r.centerX(), y = r.centerY();
                Point a, b; switch (d) { case "down": a = new Point(x, y + dy); b = new Point(x, y - dy); break; case "up": a = new Point(x, y - dy); b = new Point(x, y + dy); break;
                    case "right": a = new Point(x + dx, y); b = new Point(x - dx, y); break; case "left": a = new Point(x - dx, y); b = new Point(x + dx, y); break; default: throw new Refused("bad_request", "dir must be up, down, left or right"); }
                aside(a, b, want, r, d.equals("down") || d.equals("up")); touch(a, b, 400); break; }
            // A finger that starts on this very thing. "dir" is where the finger goes.
            case "swipe": {
                if (want == null) throw new Refused("bad_request", "swipe needs an element"); Rect r = new Rect(want.box); if (!r.intersect(0, 0, size.x, size.y)) throw new Refused("off_screen", "that element is outside the screen"); uncovered(want, new Point(r.centerX(), r.centerY()));
                int x = r.centerX(), y = r.centerY(), dx = r.width() * 2 / 5, dy = Math.max(r.height() * 2 / 5, size.y / 5); Point a = new Point(x, y), b; // a finger on a small handle has to go further than the handle
                switch (q.getString("dir")) { case "left": a.x = x + dx; b = new Point(x - Math.max(dx, size.x / 5), y); break; case "right": a.x = x - dx; b = new Point(x + Math.max(dx, size.x / 5), y); break; case "up": b = new Point(x, y - dy); break; case "down": b = new Point(x, y + dy); break; default: throw new Refused("bad_request", "dir must be up, down, left or right"); }
                b.x = Math.max(1, Math.min(size.x - 2, b.x)); b.y = Math.max(1, Math.min(size.y - 2, b.y)); touch(a, b, 250); break; }
            case "double": { Point p = point(q, want); if (want != null) uncovered(want, p); touch(p, p, 40); SystemClock.sleep(90); touch(p, p, 40); break; }
            case "drag": { // many lists let go of an item only after a long press
                Item to = null; int n = q.getInt("to"); if (want == null || n < 1 || n > before.items.size()) throw new Refused("no_element", "drag needs two elements"); for (Item i : last.items) if (i.layer == before.items.get(n - 1).layer && i.key().equals(before.items.get(n - 1).key())) { to = i; break; }
                if (to == null) throw new Refused("old_screen", "the place to drag to moved or is gone"); JSONObject none = new JSONObject(); Point a = point(none, want), b = point(none, to); uncovered(want, a); uncovered(to, b); drag(a, b); break; }
            case "set": if (want == null) throw new Refused("bad_request", "set needs an element"); uncovered(want, new Point(want.box.centerX(), want.box.centerY())); set(want, q.getString("value").trim()); break;
            // A slow finger that stops where it is let go, for handles of a frame or a trim bar. "by" is a part of the screen in percent.
            case "nudge": { Point a = point(q, want), b = new Point(a); if (want != null) uncovered(want, a); double by = Math.max(0.5, Math.min(95, q.getDouble("by"))) / 100;
                switch (q.getString("dir")) { case "left": b.x -= Math.round(by * size.x); break; case "right": b.x += Math.round(by * size.x); break; case "up": b.y -= Math.round(by * size.y); break; case "down": b.y += Math.round(by * size.y); break; default: throw new Refused("bad_request", "dir must be up, down, left or right"); }
                b.x = Math.max(1, Math.min(size.x - 2, b.x)); b.y = Math.max(1, Math.min(size.y - 2, b.y)); slide(a, b); break; }
            case "zoom": pinch(want != null ? want.box : new Rect(0, size.y / 5, size.x, size.y * 4 / 5), q.optBoolean("out")); break;
            case "rotate": rotate(want != null ? want.box : new Rect(0, size.y / 5, size.x, size.y * 4 / 5), q.optString("dir")); break;
            case "refresh": refresh(); break;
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
        long end = SystemClock.uptimeMillis() + (kind.equals("refresh") ? 3500 : 1200); while (typed == null && SystemClock.uptimeMillis() < end && look().number == number && !told(last.app)) SystemClock.sleep(60);
        boolean settled = settle(said != null && Mic.recording() ? 400 : q.optLong("ms", 6000)); // while something records, a clock runs on the screen
        boolean ours = false, twice = false; if (held >= 0) {
            // A link may have to be fetched before it can be copied.
            boolean slow = want != null && (want.text + " " + want.label + " " + want.id).toLowerCase(Locale.ROOT).matches("(?s).*(copy|salin).*"); for (long till = SystemClock.uptimeMillis() + 2000; slow && stamp() == held && SystemClock.uptimeMillis() < till; ) SystemClock.sleep(80);
            JSONObject c = null; try { c = clerk("stamp"); } catch (Refused e) { } long at = c == null ? held : c.getLong("at");
            if (at != held) { boolean told = !c.getString("by").isEmpty(); ours = at > 0 && (!told || c.getString("by").equals(front));
                // Where Android does not say who copied, only a text that the person did not copy before is from our step.
                if (ours && !told) { boolean other = false; try { String t = clerk("all").getString("text"); other = !guard.wasTheirs(t); twice = !other; } catch (Refused e) { } ours = other; } copied = ours ? at : 0; for (long till = SystemClock.uptimeMillis() + 800; ours && !tidy() && SystemClock.uptimeMillis() < till; ) SystemClock.sleep(50); } // another app that copied meanwhile is not our step
        }
        boolean fresh = (copies || kind.equals("drag")) && guard.came && !came, undone, lost; List<Item> hit = new ArrayList<>(); if (fresh) for (Item i : last.items) if (i.hidden && i.edit) hit.add(i); undone = fresh && undo(then); lost = !undone && lost(hit, then);
        JSONObject r = reply(q).put("changed", last.number != number || told(last.app)).put("settled", settled);
        if (undone || lost) r.getJSONObject("screen").put(undone ? "undone" : "lost", true); if (twice) r.put("same", true); if (ours) r.put("copied", copied); if (typed != null) r.put("typed", typed); if (said != null) r.put("recorded", said);
        return r;
    }
    /** Presses the button that records, and once the app does, plays a sound file into the microphone; without one, the video that the camera was given. `hold` lets go only at the end. */
    JSONObject record(Point p, String file, boolean hold) throws Exception {
        String film = Camera.film(); boolean own = file.isEmpty(); if (own && film == null) throw new Refused("nothing_ready", "there is nothing to be recorded: no sound was given and the camera sees no video");
        short[] s = Mic.sound(own ? film : file); if (s == null && !own) throw new Refused("bad_file", "there is no sound in this file"); Mic m = Mic.open(); long t = press(p); boolean up = false, whole = true, began;
        try {
            if (!hold) { SystemClock.sleep(60); up = true; send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, p.x, p.y)); }
            began = Mic.await(Mic.START_MS); if (!began) { if (!up) { up = true; cancel(t, p); } Mic.shut(); look(); throw new Refused("not_recording", "the button was pressed, but nothing began to record within " + Mic.START_MS / 1000 + " seconds. A permission question may be in the way, or it is another button"); }
            SystemClock.sleep(200); if (film != null) Camera.play(); if (s != null) whole = m.play(s); if (own) { long end = SystemClock.uptimeMillis() + Mic.MOST * 1000L; while (Camera.rolling() && Mic.recording() && SystemClock.uptimeMillis() < end) SystemClock.sleep(50); } SystemClock.sleep(300);
            if (hold) { up = true; send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, p.x, p.y)); }
        } finally { if (!up) cancel(t, p); }
        // Silence until the app stops: without it the recording could break off.
        new Thread(() -> { try { for (int quiet = 0; quiet < 10; SystemClock.sleep(100)) quiet = Mic.recording() ? 0 : quiet + 1; } catch (Exception e) { } Mic.shut(); }, "hush").start();
        return new JSONObject().put("seconds", s == null ? 0 : s.length / 2 / Mic.RATE).put("whole", whole);
    }
    /** Presses a play button and records what it plays, until it is quiet. */
    JSONObject hear(JSONObject q) throws Exception {
        Item want = item(q); look(); Item now = null; for (Item i : last.items) if (i.layer == want.layer && i.key().equals(want.key())) { now = i; break; } if (now == null) throw new Refused("old_screen", "that element moved or is gone"); Point p = point(q, now); uncovered(now, p);
        return Ear.listen(Math.max(500, Math.min(Mic.MOST * 1000, q.optInt("ms", 60000))), true, 2500, () -> touch(p, p, 60));
    }
    static String pkg(String p) throws Refused { if (!PACKAGE.matcher(p).matches()) throw new Refused("bad_request", "bad app name"); return p; }

    Point point(JSONObject q, Item i) throws Exception {
        if (i != null) { Rect r = new Rect(i.box); if (!r.intersect(0, 0, size.x, size.y)) throw new Refused("off_screen", "that element is outside the screen"); return new Point(r.centerX(), r.centerY()); }
        int x = q.getInt("x"), y = q.getInt("y"); if (x < 0 || y < 0 || x >= size.x || y >= size.y) throw new Refused("off_screen", "outside the screen"); return new Point(x, y);
    }
    /** Since Android 17 the bar with Paste stays open over a text box, and takes the touches around it too. It goes away when the cursor moves, which then goes back. True when it was that and nothing else moved. */
    boolean unbar(Item i, Point p) throws Exception {
        AccessibilityWindowInfo bar = null; for (AccessibilityWindowInfo w : ui.getWindows()) { Rect b = new Rect(); w.getBoundsInScreen(b); if (w.getLayer() > i.layer && b.contains(p.x, p.y)) { boolean is = false; for (Item x : last.items) is |= x.layer == w.getLayer() && x.id.contains("floating_toolbar"); if (bar != null || !is) return false; bar = w; } }
        AccessibilityNodeInfo n = ui.findFocus(AccessibilityNodeInfo.FOCUS_INPUT); if (bar == null || n == null || !n.isEditable() || n.isShowingHintText()) return false; int at = n.getTextSelectionStart(), most = str(n.getText()).length(); if (at < 0 || at != n.getTextSelectionEnd() || most == 0) return false;
        for (int k : at > 0 ? new int[]{KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT} : new int[]{KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_DPAD_LEFT}) { long t = SystemClock.uptimeMillis(); row(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, k, 0), new KeyEvent(t, t, KeyEvent.ACTION_UP, k, 0)); SystemClock.sleep(50); }
        // It fades out, which can take more than half a second.
        for (long end = SystemClock.uptimeMillis() + 2000; SystemClock.uptimeMillis() < end; ) {
            boolean there = false; for (AccessibilityWindowInfo w : ui.getWindows()) there |= w.getId() == bar.getId(); if (there) { SystemClock.sleep(50); continue; }
            Rect was = new Rect(i.box), now = new Rect(); if (!i.node.refresh()) return false; i.node.getBoundsInScreen(now); int layer = bar.getLayer(); last.windows.removeIf(w -> (int) w[0] == layer); return now.contains(was);
        }
        return false;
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
    /** Hold, then move slowly, then rest before letting go. */
    void drag(Point a, Point b) throws Refused {
        long t = press(a); boolean up = false;
        try {
            SystemClock.sleep(700); long go = SystemClock.uptimeMillis();
            for (float k = 0; k < 1; ) { SystemClock.sleep(16); k = Math.min(Math.min(1f, k + 0.1f), (SystemClock.uptimeMillis() - go) / 800f); send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_MOVE, a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k)); }
            SystemClock.sleep(300); send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, b.x, b.y)); up = true;
        } finally { if (!up) cancel(t, b); }
    }
    /** A finger that begins on a wheel, a slider or a smaller list would move that instead: begin beside it, or a little further. */
    void aside(Point a, Point b, Item want, Rect r, boolean upright) {
        int[] ways = {0, r.width() * 45 / 100, -r.width() * 45 / 100}; int len = upright ? b.y - a.y : b.x - a.x;
        for (int back = 0; back < 5; back++) for (int side : ways) {
            int x = a.x, y = a.y; if (upright) { x += side; y += len / 6 * back; } else { x += len / 6 * back; y += side == 0 ? 0 : (side > 0 ? 1 : -1) * r.height() * 45 / 100; } boolean free = true;
            for (Item i : last.items) if ((i.scroll || i.range != null) && i.box.contains(x, y) && (want == null ? (long) i.box.width() * i.box.height() < (long) size.x * size.y * 2 / 5 : i.node != want.node && want.box.contains(i.box) && !i.box.contains(want.box))) { free = false; break; }
            if (free) { if (upright) { a.x = x; b.x = x; a.y = y; } else { a.y = y; b.y = y; a.x = x; } return; }
        }
    }
    /** Slow, and still at the end, so that nothing flies on. */
    void slide(Point a, Point b) throws Refused { slide(a, b, 350 + (int) Math.hypot(b.x - a.x, b.y - a.y)); }
    void slide(Point a, Point b, int ms) throws Refused {
        long t = press(a); boolean up = false;
        try {
            SystemClock.sleep(60); long go = SystemClock.uptimeMillis();
            for (float k = 0; k < 1; ) { SystemClock.sleep(16); k = Math.min(Math.min(1f, k + 0.1f), (SystemClock.uptimeMillis() - go) / (float) ms); send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_MOVE, a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k)); }
            for (int k = 0; k < 4; k++) { SystemClock.sleep(30); send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_MOVE, b.x, b.y)); }
            send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, b.x, b.y)); up = true;
        } finally { if (!up) cancel(t, b); }
    }
    /** Puts a slider or a wheel on a value, as a finger does, and checks what it says then. */
    void set(Item w, String v) throws Exception {
        if (w.range == null) { if (!w.kind.equals("NumberPicker")) throw new Refused("not_settable", "this does not say its value, so it cannot be set to one; move it with nudge and look"); turn(w, v); return; }
        float lo = w.range[0], hi = w.range[1]; Float to = number(v.replace("%", "")); if (to == null) { if (v.equalsIgnoreCase("max")) to = hi; else if (v.equalsIgnoreCase("min")) to = lo; else throw new Refused("bad_request", "value must be a number, a percentage, min or max"); } else if (v.endsWith("%")) to = lo + (hi - lo) * to / 100;
        if (to < lo || to > hi) throw new Refused("bad_request", "it goes from " + lo + " to " + hi); boolean whole = w.node.getRangeInfo() != null && w.node.getRangeInfo().getType() == AccessibilityNodeInfo.RangeInfo.RANGE_TYPE_INT; if (whole) to = (float) Math.round(to); float near = whole ? 0.5f : (hi - lo) / 200;
        boolean tall = w.box.height() > w.box.width() * 3 / 2; int pad = Math.min(w.box.width(), w.box.height()) / 3, len = (tall ? w.box.height() : w.box.width()) - 2 * pad; float now = w.range[2], goal = to;
        for (int n = 0; n < 4 && Math.abs(now - to) > near; n++) { slide(at(w, now, tall, pad, len), at(w, goal, tall, pad, len)); SystemClock.sleep(150); Float is = value(w.node); if (is == null) return; if (is == now && n > 0) break; now = is; goal = Math.max(lo, Math.min(hi, goal + (to - is))); }
        if (Math.abs(now - to) > near) { Bundle b = new Bundle(); b.putFloat(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE, to); w.node.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_PROGRESS.getId(), b); SystemClock.sleep(150); Float is = value(w.node); if (is != null) now = is; }
        if (Math.abs(now - to) > near * 2) throw new Refused("not_set", "it stands at " + now + " now, not at " + to);
    }
    Point at(Item w, float v, boolean tall, int pad, int len) { float f = (v - w.range[0]) / (w.range[1] - w.range[0]); return tall ? new Point(w.box.centerX(), Math.round(w.box.bottom - pad - f * len)) : new Point(Math.round(w.box.left + pad + f * len), w.box.centerY()); }
    static Float value(AccessibilityNodeInfo n) { return n.refresh() && n.getRangeInfo() != null ? n.getRangeInfo().getCurrent() : null; }
    static Float number(String s) { try { return Float.parseFloat(s.trim().replace(',', '.')); } catch (NumberFormatException e) { return null; } }
    /** What a wheel stands at: the text in its middle. */
    static String wheel(AccessibilityNodeInfo n) { for (int k = 0; k < n.getChildCount(); k++) { AccessibilityNodeInfo c = n.getChild(k); if (c != null && c.isEditable()) return str(c.getText()); } return n.getChildCount() == 0 || n.getChild(n.getChildCount() / 2) == null ? "" : str(n.getChild(n.getChildCount() / 2).getText()); }
    static boolean same(String a, String b) { Float x = rank(a), y = rank(b); if (x != null && y != null) return x.equals(y); a = a.trim().toLowerCase(Locale.ROOT); b = b.trim().toLowerCase(Locale.ROOT); return a.equals(b) || a.length() > 2 && b.length() > 2 && (a.startsWith(b) || b.startsWith(a)); }
    static final String[][] MONTHS = {{"jan"}, {"feb"}, {"mar"}, {"apr"}, {"may", "mei"}, {"jun"}, {"jul"}, {"aug", "agu", "agt"}, {"sep"}, {"oct", "okt"}, {"nov"}, {"dec", "des"}};
    /** Where it stands in its order: a number, or a month by its name. */
    static Float rank(String s) { Float n = number(s); if (n != null) return n; s = s.trim().toLowerCase(Locale.ROOT); if (s.length() < 3 || s.length() > 9) return null; for (int k = 0; k < 12; k++) for (String m : MONTHS[k]) if (s.startsWith(m)) return k + 1f; return null; }
    void turn(Item w, String v) throws Exception {
        int row = w.box.height() / 3, dir = 1, still = 0; String first = wheel(w.node), now = first; float px = row; long end = SystemClock.uptimeMillis() + 25000; if (now.isEmpty()) throw new Refused("not_settable", "this wheel does not say what it stands at; move it with nudge and look");
        while (!same(now, v)) {
            if (SystemClock.uptimeMillis() > end) throw new Refused("not_set", "it stands at " + now + " now; " + v + " did not come up");
            Float a = rank(now), b = rank(v); float rows = a != null && b != null ? Math.max(-14, Math.min(14, b - a)) : dir; Point p = new Point(w.box.centerX(), w.box.centerY()), t = new Point(p.x, Math.max(1, Math.min(size.y - 2, Math.round(p.y - rows * px)))); slide(p, t, 250 + Math.abs(t.y - p.y) / 2);
            String is = now; for (int k = 0, calm = 0; k < 16 && calm < 4; k++) { SystemClock.sleep(50); w.node.refresh(); fresh(); String x = wheel(w.node); calm = x.equals(is) && (k > 5 || !x.equals(now)) ? calm + 1 : 0; is = x; } Float c = rank(is); if (a != null && b != null && c != null && !c.equals(a) && Math.signum(c - a) == Math.signum(b - a) && Math.abs(c - a) < 20) px = Math.max(row / 3f, Math.min(row * 2f, Math.abs(t.y - p.y) / Math.abs(c - a)));
            if (is.equals(now)) { if (++still == 2 && a == null) dir = -dir; if (still > 3) throw new Refused("not_set", "it stands at " + now + " and does not go on to " + v); } else { still = 0; now = is; if (a == null && now.equals(first)) throw new Refused("not_set", "it stands at " + now + "; " + v + " is not on this wheel"); }
        }
    }
    /** Two fingers that move apart (larger) or together (smaller). */
    void pinch(Rect box, boolean out) throws Refused {
        Rect r = visible(box); float near = Math.max(r.width() * 0.08f, 30), far = Math.max(r.width() * 0.42f, 120); fingers(r.centerX(), r.centerY(), out ? far : near, out ? near : far, 0, 500);
    }
    /** Two fingers turn a quarter around the middle. To the right is clockwise. */
    void rotate(Rect box, String dir) throws Refused {
        if (!dir.equals("left") && !dir.equals("right")) throw new Refused("bad_request", "dir must be left or right"); Rect r = visible(box); float far = Math.max(Math.min(r.width(), r.height()) * 0.4f, 120);
        fingers(r.centerX(), r.centerY(), far, far, dir.equals("right") ? Math.PI / 2 : -Math.PI / 2, 700);
    }
    Rect visible(Rect box) throws Refused { Rect r = new Rect(box); if (!r.intersect(0, 0, size.x, size.y)) throw new Refused("off_screen", "that element is outside the screen"); return r; }
    /** Two fingers on both sides of a point: how far from it at first and at the end, and how far around it they go. */
    void fingers(int x, int y, float from, float to, double turn, long ms) throws Refused {
        long t = press(new Point((int) (x - from), y)); boolean up = false; int second = MotionEvent.ACTION_POINTER_DOWN | 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT, lift = MotionEvent.ACTION_POINTER_UP | 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT;
        try {
            send(two(t, second, x, y, from, 0)); long go = SystemClock.uptimeMillis();
            for (float k = 0; k < 1; ) { SystemClock.sleep(16); k = Math.min(Math.min(1f, k + 0.1f), (SystemClock.uptimeMillis() - go) / (float) ms); send(two(t, MotionEvent.ACTION_MOVE, x, y, from + (to - from) * k, turn * k)); }
            SystemClock.sleep(80); send(two(t, lift, x, y, to, turn)); send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, (int) (x - to * Math.cos(turn)), (int) (y - to * Math.sin(turn)))); up = true;
        } finally { if (!up) cancel(t, new Point(x, y)); }
    }
    static MotionEvent two(long down, int action, float x, float y, float apart, double angle) {
        MotionEvent.PointerProperties[] p = new MotionEvent.PointerProperties[2]; MotionEvent.PointerCoords[] c = new MotionEvent.PointerCoords[2];
        for (int k = 0; k < 2; k++) { float r = k == 0 ? -apart : apart; p[k] = new MotionEvent.PointerProperties(); p[k].id = k; p[k].toolType = MotionEvent.TOOL_TYPE_FINGER; c[k] = new MotionEvent.PointerCoords(); c[k].x = x + (float) (r * Math.cos(angle)); c[k].y = y + (float) (r * Math.sin(angle)); c[k].pressure = 1; c[k].size = 1; }
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 2, p, c, 0, 0, 1, 1, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0);
    }
    /** The largest list on the screen that goes up and down, not one that only turns pages. */
    Item list() { Item best = null; for (Item i : last.items) if (i.scroll && !i.kind.contains("Pager") && !i.kind.contains("Horizontal") && i.box.height() >= size.y / 3 && (best == null || i.box.width() * i.box.height() > best.box.width() * best.box.height())) best = i; return best; }
    /** Up to the top of the list, then pull it down as a person does. */
    void refresh() throws Refused {
        Item l = list();
        for (int k = 0; k < 15 && l != null && l.node.getActionList().contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD); k++) {
            int was = last.number; Rect r = l.box; touch(new Point(r.centerX(), r.top + r.height() / 4), new Point(r.centerX(), r.top + r.height() * 9 / 10), 150); SystemClock.sleep(250); if (look().number == was) break; l = list(); }
        Rect r = l != null ? new Rect(l.box) : new Rect(0, size.y / 5, size.x, size.y * 4 / 5); r.top = Math.max(r.top, size.y / 12); // not from the edge: that opens the notifications
        touch(new Point(r.centerX(), r.top + r.height() / 8), new Point(r.centerX(), r.top + r.height() * 7 / 8), 600);
    }

    // ---- notifications ----
    static Object[] active() throws Exception {
        // Android would write down which app asked, but we are no app, and its own bookkeeping then fails: tell it that there is nothing to write down.
        try { java.lang.reflect.Field f = android.app.AppOpsManager.class.getDeclaredField("sConfig"); f.setAccessible(true); f.set(null, Class.forName("com.android.internal.app.MessageSamplingConfig").getConstructor(int.class, int.class, long.class).newInstance(-1, 0, Long.MAX_VALUE)); } catch (ReflectiveOperationException e) { System.err.println("no sampling setting: " + e); }
        Object m = Class.forName("android.app.INotificationManager$Stub").getMethod("asInterface", android.os.IBinder.class).invoke(null, android.os.ServiceManager.getService("notification")); String me = android.os.Process.myUid() == 0 ? "android" : "com.android.shell";
        try { return (Object[]) m.getClass().getMethod("getActiveNotificationsWithAttribution", String.class, String.class).invoke(m, me, null); } catch (NoSuchMethodException e) { return (Object[]) m.getClass().getMethod("getActiveNotifications", String.class).invoke(m, me); }
    }
    /** One notification. `own` is what Android gave, which only an adb with the rights of root gets. */
    static final class Note { String key = "", app = "", title = "", text = ""; long at; boolean summary, group, opens; android.service.notification.StatusBarNotification own; }
    /** As root Android hands them over whole. A phone that was not opened up gives `adb shell` only a list of names, and each one as a text when asked for it, so those of other apps are never read. */
    static List<Note> posted(Set<String> apps) throws Exception {
        List<Note> l = new ArrayList<>(); Object[] all = null; Throwable no = null;
        if (android.os.Process.myUid() == 0) try { all = active(); } catch (java.lang.reflect.InvocationTargetException e) { no = e.getCause(); }
        if (all != null) { for (Object o : all) { Note n = new Note(); n.own = (android.service.notification.StatusBarNotification) o; android.app.Notification x = n.own.getNotification(); n.key = n.own.getKey(); n.app = n.own.getPackageName(); n.at = n.own.getPostTime(); n.summary = (x.flags & android.app.Notification.FLAG_GROUP_SUMMARY) != 0; n.group = n.own.isGroup(); n.opens = x.contentIntent != null; if (apps.contains(n.app)) words(n, x.extras); l.add(n); } return l; }
        for (String key : run("cmd", "notification", "list").split("\n")) {
            String[] k = key.trim().split("\\|", 4); if (k.length < 4 || !k[0].matches("-?\\d+")) continue; Note n = new Note(); n.key = key.trim(); n.app = k[1]; // whose it is stands in its name
            n.summary = key.contains("|g:Aggregate_") || key.contains("|ranker_group"); if (apps.contains(n.app)) { String t = run("cmd", "notification", "get", n.key); if (!t.contains("extras={")) continue; read(n, t); } l.add(n); }
        if (l.isEmpty() && no != null) throw new Refused("no_notices", "Android does not show the notifications of this phone to the agent"); return l;
    }
    static void words(Note n, Bundle x) {
        String t = str(x.getCharSequence("android.bigText")); if (t.isEmpty()) t = str(x.getCharSequence("android.text")); CharSequence[] lines = x.getCharSequenceArray("android.textLines"); if (lines != null && lines.length > 0) { StringBuilder b = new StringBuilder(); for (CharSequence c : lines) b.append(b.length() == 0 ? "" : "\n").append(str(c)); t = b.toString(); }
        android.os.Parcelable[] talk = x.getParcelableArray("android.messages"); List<String[]> said = new ArrayList<>(); if (talk != null) for (android.os.Parcelable m : talk) if (m instanceof Bundle) said.add(new String[] {str(((Bundle) m).getCharSequence("sender")), str(((Bundle) m).getCharSequence("text"))});
        n.title = str(x.getCharSequence("android.title")); n.text = talk(said, t);
    }
    /** A chat: all that waits there, not only the last message. */
    static String talk(List<String[]> said, String t) { if (said.size() < 2) return t; StringBuilder b = new StringBuilder(); for (String[] m : said.subList(Math.max(0, said.size() - 8), said.size())) b.append(b.length() == 0 ? "" : "\n").append(m[0].isEmpty() ? "" : m[0] + ": ").append(m[1]); return b.toString(); }
    /** The text in which Android describes one notification. */
    static void read(Note n, String t) {
        int from = t.indexOf("extras={"); String head = t.substring(0, from), all = t.substring(from); java.util.regex.Matcher m = Pattern.compile("(?m)^ +flags=(\\S+)").matcher(head);
        if (m.find()) { String f = m.group(1); n.summary = f.startsWith("0x") ? (Long.decode(f) & android.app.Notification.FLAG_GROUP_SUMMARY) != 0 : f.contains("GROUP_SUMMARY"); }
        n.opens = !head.contains("contentIntent=null"); n.group = !head.contains("groupKey=" + n.key); m = Pattern.compile("(?m)^ +mUpdateTimeMs=(\\d+)").matcher(t); while (m.find()) n.at = Long.parseLong(m.group(1)); // the last one: a text can hold anything
        // Every entry begins on a line of its own, as far in as the first one, with its name and kind; the parts of a list stand two further in. A text can hold such lines too: it then ends early, and the first of each name counts.
        String[] line = all.split("\n"); LinkedHashMap<String, List<String>> x = new LinkedHashMap<>(); List<String> now = null; String deep = line.length < 2 ? "" : line[1].replaceAll("\\S.*", ""); Pattern one = Pattern.compile("([\\w.]+)=(?:null|\\w+(\\[\\])? \\((.*))"), part = Pattern.compile("  \\[\\d+\\] (.*)"); boolean list = false;
        for (int k = 1; k < line.length && !line[k].equals(deep.substring(Math.min(4, deep.length())) + "}"); k++) {
            String in = line[k].startsWith(deep) ? line[k].substring(deep.length()) : ""; m = one.matcher(in);
            if (m.matches()) { list = m.group(2) != null; now = new ArrayList<>(); if (!list && m.group(3) != null) now.add(m.group(3)); if (!x.containsKey(m.group(1))) x.put(m.group(1), now); continue; }
            m = part.matcher(in); if (list && m.matches()) now.add(m.group(1)); else if (now != null && !now.isEmpty()) now.set(now.size() - 1, now.get(now.size() - 1) + "\n" + line[k]);
        }
        n.title = word(x, "android.title"); String text = word(x, "android.bigText"); if (text.isEmpty()) text = word(x, "android.text");
        List<String> lines = x.get("android.textLines"), talk = x.get("android.messages"); if (lines != null && !lines.isEmpty()) text = String.join("\n", lines); List<String[]> said = new ArrayList<>();
        if (talk != null) for (String b : talk) said.add(new String[] {part(b, "sender"), part(b, "text")}); n.text = talk(said, text);
    }
    static String word(Map<String, List<String>> x, String name) { List<String> l = x.get(name); String t = l == null || l.isEmpty() ? "" : l.get(0); return t.endsWith(")") ? t.substring(0, t.length() - 1) : t; }
    static String part(String bundle, String name) { java.util.regex.Matcher m = Pattern.compile("(?s)(?:\\[\\{|, )" + name + "=(.*?)(?=, (?!" + name + "=)(?:text|time|sender|sender_person|type|uri|extras|remote_input_history)=|\\}\\]$)").matcher(bundle); return m.find() && !m.group(1).equals("null") ? m.group(1) : ""; }
    /** What waits in the notifications, the newest first. Only of the apps in "apps"; of the others only how many there are. With "open", that one is opened. */
    JSONObject notices(JSONObject q) throws Exception {
        Set<String> apps = new HashSet<>(); JSONArray a = q.getJSONArray("apps"); for (int k = 0; k < a.length(); k++) apps.add(a.getString(k)); List<Note> all = posted(apps), l = new ArrayList<>(); int others = 0;
        for (Note n : all) { if (n.summary && all.size() > 1 && members(all, n) > 0) continue; if (apps.contains(n.app)) l.add(n); else others++; }
        l.sort((x, y) -> Long.compare(y.at, x.at)); String open = q.optString("open");
        if (!open.isEmpty()) {
            for (Note n : l) if (n.key.equals(open)) { if (!n.opens) throw new Refused("no_notice", "that notification opens nothing"); look(); int was = last.number; if (n.own != null) show(n); else reach(n, all);
                long end = SystemClock.uptimeMillis() + 4000; while (SystemClock.uptimeMillis() < end && (look().number == was || !apps.contains(last.app))) SystemClock.sleep(80); settle(6000); return new JSONObject().put("screen", json(last)); }
            throw new Refused("no_notice", "that notification is gone");
        }
        JSONArray r = new JSONArray(); long now = System.currentTimeMillis();
        for (Note n : l) { if (r.length() == 40) break; r.put(new JSONObject().put("key", n.key).put("app", n.app).put("title", n.title).put("text", n.text.length() > CUT ? n.text.substring(0, CUT) : n.text).put("minutes", Math.max(0, now - n.at) / 60000)); }
        return new JSONObject().put("notices", r).put("others", others);
    }
    static String clipped(boolean all) throws Exception { android.content.ClipData c = (android.content.ClipData) clipboard("getPrimaryClip"); if (c == null || c.getItemCount() == 0) throw new Refused("no_clip", "nothing was copied on the phone"); if (!all && c.getDescription().getExtras() != null && c.getDescription().getExtras().getBoolean("android.content.extra.IS_SENSITIVE")) throw new Refused("password", "what was copied is marked as secret"); android.content.ClipData.Item i = c.getItemAt(0); String t = i.getText() != null ? str(i.getText()) : i.getUri() != null ? i.getUri().toString() : ""; if (t.isEmpty()) throw new Refused("no_clip", "what was copied is not text"); return t; }
    /** The time of what our own last step copied: Android's own mark, another one for each copy, also of the same text. 0 when there is none. */
    long copied = 0; Process clerk; BufferedReader says;
    /** What was copied last. `own` is the number that a step of ours gave: the text is told only if it is still from that step. `check` only asks whether it is. */
    JSONObject clip(JSONObject q) throws Exception {
        boolean mine = q.has("own"); long own = mine ? q.optLong("own", -1) : 0; if (mine && (own <= 0 || own != copied || own != stamp())) throw new Refused("not_yours", "it was not copied by the last step of the agent that copied something");
        long before = stamp(); if (before <= 0) throw new Refused("no_clip", "Android does not say when something was copied"); if (q.optBoolean("check")) return new JSONObject().put("number", before); String t = clerk("text").getString("text");
        if (stamp() != before || mine && before != own) throw new Refused("not_yours", "something else was copied just now"); return new JSONObject().put("text", t).put("number", before);
    }
    /** -1 when Android does not say. */
    long stamp() { try { return clerk("stamp").getLong("at"); } catch (Exception e) { return -1; } }
    JSONObject clerk(String ask) throws Exception {
        JSONObject r; if (android.os.Process.myUid() != 0) r = Clip.answer(ask); else {
            String l = null; for (int go = 0; go < 2 && l == null; go++) {
                if (clerk == null) { ProcessBuilder b = new ProcessBuilder("app_process", "/", "plan6.Clip"); b.environment().put("CLASSPATH", System.getenv("CLASSPATH")); b.redirectError(new java.io.File("/dev/null")); clerk = b.start(); says = new BufferedReader(new InputStreamReader(clerk.getInputStream(), StandardCharsets.UTF_8)); }
                try { clerk.getOutputStream().write((ask + "\n").getBytes("UTF-8")); clerk.getOutputStream().flush(); l = says.readLine(); } catch (java.io.IOException e) { } if (l == null) { clerk.destroy(); clerk = null; }
            }
            if (l == null) throw new Refused("no_clip", "Android did not say what was copied"); r = new JSONObject(l); }
        if (r.has("error")) throw new Refused(r.getString("error"), r.getString("why")); return r;
    }
    /** When something was copied last, and by which app where Android tells (12 and later). */
    static JSONObject stamped() throws Exception {
        android.content.ClipDescription d = (android.content.ClipDescription) clipboard("getPrimaryClipDescription"); String by = null; if (d != null) try { by = (String) clipboard("getPrimaryClipSource"); } catch (Exception e) { } return new JSONObject().put("at", d == null ? 0 : d.getTimestamp()).put("by", by == null ? "" : by);
    }
    /** What was copied last. Its shape differs between the versions of Android, so the arguments are matched by their kind. */
    static Object clipboard(String ask) throws Exception {
        Object c = Class.forName("android.content.IClipboard$Stub").getMethod("asInterface", android.os.IBinder.class).invoke(null, android.os.ServiceManager.getService("clipboard"));
        for (java.lang.reflect.Method m : c.getClass().getMethods()) if (m.getName().equals(ask)) { Class<?>[] t = m.getParameterTypes(); Object[] a = new Object[t.length]; for (int k = 0; k < t.length; k++) a[k] = t[k] == int.class ? (Object) 0 : k == 0 ? "com.android.shell" : null; return m.invoke(c, a); }
        throw new Refused("no_clip", "this Android does not tell what was copied");
    }
    // ---- what a person does ----
    final ArrayDeque<JSONObject> seen = new ArrayDeque<>(); Set<String> follow;
    /** The messages that apps showed for a moment since the last action: app, words. Often the only sign that something was saved. */
    final ArrayDeque<String[]> brief = new ArrayDeque<>();
    boolean told(String app) { synchronized (brief) { for (String[] b : brief) if (b[0].equals(app)) return true; } return false; }
    /** With apps: write down from now on what is done in them. Without: stop and give it back. */
    JSONObject follow(JSONObject q) throws Exception {
        JSONArray a = q.optJSONArray("apps");
        if (touches != null) { touches.close(); touches = null; }
        if (a != null) { Set<String> s = new HashSet<>(); for (int k = 0; k < a.length(); k++) s.add(a.getString(k)); synchronized (seen) { seen.clear(); follow = s; } try { touches = new Touches(); } catch (Throwable e) { System.err.println("only what the apps tell is seen: " + e); } return new JSONObject().put("seen", new JSONArray()); }
        synchronized (seen) { JSONArray r = new JSONArray(seen); seen.clear(); follow = null; return new JSONObject().put("seen", r); }
    }
    void event(android.view.accessibility.AccessibilityEvent e) {
        try {
            if (e.getEventType() == android.view.accessibility.AccessibilityEvent.TYPE_NOTIFICATION_STATE_CHANGED) {
                if (!str(e.getClassName()).startsWith("android.widget.Toast")) return; StringBuilder b = new StringBuilder(); for (CharSequence c : e.getText()) if (c != null && c.length() > 0) b.append(b.length() == 0 ? "" : ", ").append(c); if (b.length() == 0) return;
                synchronized (brief) { if (brief.size() == 5) brief.pollFirst(); brief.add(new String[]{str(e.getPackageName()), b.length() > CUT ? b.substring(0, CUT) : b.toString()}); } return; }
            Touches t0 = touches; if (t0 != null) { t0.dirty = true; if (e.getEventType() != android.view.accessibility.AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED) return; } // the fingers say more
            String app = str(e.getPackageName()), what; synchronized (seen) { if (follow == null || !follow.contains(app)) return; }
            switch (e.getEventType()) { case android.view.accessibility.AccessibilityEvent.TYPE_VIEW_CLICKED: what = "tap"; break; case android.view.accessibility.AccessibilityEvent.TYPE_VIEW_LONG_CLICKED: what = "long"; break; case android.view.accessibility.AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED: what = "type"; break;
                case android.view.accessibility.AccessibilityEvent.TYPE_VIEW_SCROLLED: what = "scroll"; break; case android.view.accessibility.AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED: what = "page"; break; default: return; }
            boolean type = what.equals("type"), secret = e.isPassword(); AccessibilityNodeInfo n = what.equals("scroll") ? null : e.getSource(); if (n != null) secret |= n.isPassword(); if (type && n != null && !n.isEditable()) return; // a label that the app changed itself
            StringBuilder b = new StringBuilder(); if (!type && !what.equals("scroll")) for (CharSequence c : e.getText()) if (c != null && c.length() > 0) b.append(b.length() == 0 ? "" : ", ").append(c);
            String name = str(e.getContentDescription()), text = ""; if (name.isEmpty()) name = b.toString();
            if (type) { if (name.isEmpty() && n != null) name = str(n.getHintText()); if (!secret) { StringBuilder t = new StringBuilder(); for (CharSequence c : e.getText()) if (c != null) t.append(c); text = t.toString(); if (n != null && n.isShowingHintText()) text = ""; } }
            else if (name.isEmpty() && n != null && !what.equals("page")) { name = str(n.getContentDescription()); if (name.isEmpty() && !n.isPassword()) name = str(n.isEditable() ? n.getHintText() : n.getText()); if (name.isEmpty()) { b.setLength(0); inner(n, b, 0); name = b.toString(); } }
            if (name.isEmpty() && n != null && n.getViewIdResourceName() != null) { String v = n.getViewIdResourceName(); name = v.substring(v.indexOf('/') + 1); }
            JSONObject o = new JSONObject().put("what", what).put("app", app).put("name", name.length() > CUT ? name.substring(0, CUT) : name).put("text", text.length() > 2000 ? text.substring(0, 2000) : text).put("password", secret);
            add(o);
        } catch (Throwable x) { System.err.println("could not follow: " + x); }
    }
    void add(JSONObject o) throws JSONException {
            String what = o.getString("what"), name = o.getString("name"), app = o.getString("app"); boolean type = what.equals("type");
            // One line per burst: a text grows letter by letter, a list scrolls in many small steps.
            synchronized (seen) { JSONObject l = seen.peekLast(); if (l != null && (type || what.equals("scroll")) && l.getString("what").equals(what) && l.getString("name").equals(name) && l.getString("app").equals(app)) seen.pollLast(); if (seen.size() == 1000) seen.pollFirst(); seen.add(o); }
    }
    volatile Touches touches;
    /** Sees where fingers touch, without taking the touch away. What lies there comes from a list that was read before: many apps change their screen before they tell what was tapped, or never tell it. */
    final class Touches {
        final android.view.InputMonitor monitor; final android.view.InputEventReceiver ear; final HandlerThread thread = new HandlerThread("touches"); volatile boolean dirty = true, over, down; volatile Screen before; volatile long up; Screen then; float x, y; long at; boolean many; String page = "";
        Touches() throws Exception {
            Object m; try { Class<?> c = Class.forName("android.hardware.input.InputManagerGlobal"); m = c.getMethod("monitorGestureInput", String.class, int.class).invoke(c.getMethod("getInstance").invoke(null), "plan6", 0); } catch (ClassNotFoundException e) { m = android.hardware.input.InputManager.getInstance().monitorGestureInput("plan6", 0); }
            monitor = (android.view.InputMonitor) m; thread.start(); before = scan();
            ear = new android.view.InputEventReceiver(monitor.getInputChannel(), thread.getLooper()) { @Override public void onInputEvent(android.view.InputEvent e) { try { if (e instanceof MotionEvent) touch((MotionEvent) e); } catch (Throwable x) { System.err.println("could not follow: " + x); } finally { finishInputEvent(e, true); } } };
            new Thread(this::watch, "watch").start();
        }
        void close() { over = true; ear.dispose(); monitor.dispose(); thread.quit(); }
        /** Keeps the list fresh while no finger is down. */
        void watch() {
            long read = 0; while (!over) {
                SystemClock.sleep(60); long now = SystemClock.uptimeMillis(); if (down || now - up < 120 || !dirty && now - read < 1500) continue; dirty = false; read = now;
                try { Screen s = scan(); if (down || up > now) { dirty = true; continue; } before = s; String t = title(s); if (!t.isEmpty() && !t.equals(page) && follows(s.app)) { page = t; add(what("page", s.app, t, "")); } } catch (Throwable e) { System.err.println("could not read: " + e); }
            }
        }
        boolean follows(String app) { synchronized (seen) { return follow != null && follow.contains(app); } }
        JSONObject what(String what, String app, String name, String text) throws JSONException { return new JSONObject().put("what", what).put("app", app).put("name", name.length() > CUT ? name.substring(0, CUT) : name).put("text", text).put("password", false); }
        String title(Screen s) { for (Item i : s.items) if (!i.edit && !i.tap && !i.text.isEmpty() && i.box.bottom < size.y / 5) return i.text; return ""; }
        void touch(MotionEvent e) throws JSONException {
            switch (e.getActionMasked()) {
                case MotionEvent.ACTION_DOWN: down = true; then = before; x = e.getRawX(); y = e.getRawY(); at = e.getEventTime(); many = false; return;
                case MotionEvent.ACTION_POINTER_DOWN: many = true; return; case MotionEvent.ACTION_CANCEL: down = false; up = SystemClock.uptimeMillis(); return; case MotionEvent.ACTION_UP: break; default: return;
            }
            down = false; up = SystemClock.uptimeMillis(); dirty = true; Screen s = then; if (s == null || !follows(s.app) || s.keyboard && y >= s.keyboardTop) return;
            float dx = e.getRawX() - x, dy = e.getRawY() - y; long held = e.getEventTime() - at; Item i = under(s, Math.round(x), Math.round(y)); String name = i == null ? "" : name(i);
            if (many) { add(what("pinch", s.app, name, "")); return; }
            if (Math.abs(dx) < size.x / 25f && Math.abs(dy) < size.x / 25f) { add(what(held > 450 ? "long" : "tap", s.app, name, name.isEmpty() ? near(s) : "")); return; }
            if (Math.abs(dy) >= Math.abs(dx)) add(what("scroll", s.app, "", "")); else if ((x < size.x / 30f || x > size.x * 29 / 30f)) add(what("back", s.app, "", "")); else add(what("swipe", s.app, name, dx < 0 ? "left" : "right"));
        }
        /** The smallest thing there that can be tapped, or else the smallest one with a name. */
        Item under(Screen s, int px, int py) {
            Item best = null; for (Item i : s.items) { if (!i.box.contains(px, py)) continue; if (best == null || (i.tap || i.edit) && !(best.tap || best.edit) || (i.tap || i.edit) == (best.tap || best.edit) && (i.layer > best.layer || i.layer == best.layer && area(i) <= area(best))) best = i; } return best;
        }
        long area(Item i) { return (long) i.box.width() * i.box.height(); }
        String name(Item i) { return !i.label.isEmpty() ? i.label : !i.edit && !i.text.isEmpty() ? i.text : !i.hint.isEmpty() ? i.hint : i.id; }
        String near(Screen s) { Item b = null; double d = 1e9; for (Item i : s.items) { if (name(i).isEmpty() || i.scroll) continue; double q = Math.hypot(i.box.exactCenterX() - x, i.box.exactCenterY() - y); if (q < d) { d = q; b = i; } } return b == null ? "" : name(b).length() > 60 ? name(b).substring(0, 60) : name(b); }
    }
    /** How many others are in the group that this one stands for. */
    static int members(List<Note> all, Note s) { int n = 0; for (Note x : all) if (x != s && x.app.equals(s.app) && !x.summary) n++; return n; }
    /** Swipe down from the top edge and tap its title, as a person does: a tap on its header only folds it. In a group that is folded up the tap would open the group, so open it without. */
    void show(Note n) throws Exception {
        String title = n.title, text = n.text; if (!n.group) touch(new Point(size.x / 4, 1), new Point(size.x / 4, size.y * 3 / 4), 300);
        for (long end = SystemClock.uptimeMillis() + 3500; !n.group && SystemClock.uptimeMillis() < end; SystemClock.sleep(100)) { fresh(); for (AccessibilityWindowInfo w : ui.getWindows()) { AccessibilityNodeInfo root = w.getRoot(); if (root == null || !str(root.getPackageName()).equals("com.android.systemui")) continue;
            for (AccessibilityNodeInfo s : root.findAccessibilityNodeInfosByViewId("com.android.systemui:id/notification_stack_scroller")) { AccessibilityNodeInfo row = null; int fits = 0; for (int k = 0; k < s.getChildCount(); k++) { AccessibilityNodeInfo c = s.getChild(k); if (c != null && c.isVisibleToUser() && says(c, title, 0) != null && says(c, text, 0) != null) { row = says(c, title, 0); fits++; } }
                if (fits != 1 || title.isEmpty()) continue; Rect r = new Rect(), was = new Rect(); row.getBoundsInScreen(r);
                while (!r.equals(was) && SystemClock.uptimeMillis() < end) { SystemClock.sleep(200); was.set(r); if (!row.refresh()) break; row.getBoundsInScreen(r); } // it still slides
                if (!r.equals(was) || !r.intersect(0, 0, size.x, size.y)) continue; Point p = new Point(r.centerX(), r.centerY()); touch(p, p, 60);
                for (long e2 = SystemClock.uptimeMillis() + 2500; SystemClock.uptimeMillis() < e2; SystemClock.sleep(80)) if (look().app.equals(n.app)) break;
                return; } } } // tapped: never a second time, whatever came of it
        run("cmd", "statusbar", "collapse"); send(n.own.getNotification().contentIntent); SystemClock.sleep(500);
        if (!look().app.equals(n.app)) act(new JSONObject().put("kind", "open").put("app", n.app).put("screen", last.number)); // Android can keep it in the background
    }
    /** The same without the rights of root: open the notifications, unfold its group, go down to it and tap its title. */
    void reach(Note n, List<Note> all) throws Exception {
        Set<String> own = new HashSet<>(); for (Note x : all) if (x.app.equals(n.app) && !x.title.isEmpty()) own.add(x.title); String text = n.text.isEmpty() || n.text.contains("\n") ? "" : n.text; if (n.title.isEmpty()) throw new Refused("no_notice", "that notification has no title to find it by");
        run("cmd", "statusbar", "expand-notifications"); int down = 0; Rect was = new Rect(); long end = SystemClock.uptimeMillis() + 12000;
        look: for (SystemClock.sleep(500); SystemClock.uptimeMillis() < end; SystemClock.sleep(200)) { fresh(); AccessibilityNodeInfo hit = null, list = null; int fits = 0;
            for (AccessibilityNodeInfo s : system()) { if (named(s, "notification_stack_scroller")) list = s; if (!named(s, "expandableNotificationRow")) continue;
                List<AccessibilityNodeInfo> in = new ArrayList<>(); walk(s, 0, in); boolean group = false; for (AccessibilityNodeInfo x : in) group |= named(x, "notification_children_container");
                if (group) { boolean ours = false; for (AccessibilityNodeInfo x : in) ours |= own.contains(str(x.getText())); if (ours && s.getActionList().contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_EXPAND) && s.performAction(AccessibilityNodeInfo.ACTION_EXPAND)) { SystemClock.sleep(500); was.setEmpty(); continue look; } continue; }
                AccessibilityNodeInfo t = s.isVisibleToUser() ? says(s, n.title, 0) : null; if (t != null && t.isVisibleToUser() && says(s, text, 0) != null) { hit = t; fits++; } }
            if (fits > 1) break; // one of them may belong to another app
            Rect r = new Rect(); if (hit != null) { hit.getBoundsInScreen(r); if (!r.equals(was)) { was.set(r); continue; } } // it still slides
            if (hit != null && r.height() < 12) hit = null; // it lies still with only a strip of it in sight, so further down
            if (hit == null) { if (list == null || was.isEmpty() && down == 0 && end - SystemClock.uptimeMillis() > 11000) continue; if (++down > 12) break; list.getBoundsInScreen(r); touch(new Point(r.centerX(), r.top + r.height() * 3 / 4), new Point(r.centerX(), r.top + r.height() * 2 / 5), 300); SystemClock.sleep(300); continue; }
            Point p = new Point(r.centerX(), r.centerY()); touch(p, p, 60); for (long e2 = SystemClock.uptimeMillis() + 3000; SystemClock.uptimeMillis() < e2; SystemClock.sleep(80)) if (look().app.equals(n.app)) break; return; // tapped: never a second time, whatever came of it
        }
        run("cmd", "statusbar", "collapse"); throw new Refused("no_notice", "it could not be told apart or found in the opened notifications");
    }
    /** PendingIntent.send() needs to be in an app from Android 14 on, the call below it does not. Its first arguments differ between versions. */
    static void send(android.app.PendingIntent p) throws Exception {
        Object target = android.app.PendingIntent.class.getMethod("getTarget").invoke(p), m = Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null);
        for (java.lang.reflect.Method f : Class.forName("android.app.IActivityManager").getMethods()) if (f.getName().equals("sendIntentSender")) {
            Class<?>[] t = f.getParameterTypes(); Object[] a = new Object[t.length]; for (int k = 0; k < t.length; k++) a[k] = t[k] == int.class ? (Object) 0 : t[k].getName().equals("android.content.IIntentSender") ? target : null;
            try { f.invoke(m, a); } catch (java.lang.reflect.InvocationTargetException e) { throw new Refused("no_notice", "that notification could not be opened: " + e.getCause()); } return;
        }
        throw new Refused("no_notice", "this Android version has another way to open notifications");
    }
    /** The part that says exactly this. */
    static AccessibilityNodeInfo says(AccessibilityNodeInfo n, String t, int depth) { if (t.isEmpty() || str(n.getText()).equals(t)) return n; for (int k = 0; k < n.getChildCount() && depth < 20; k++) { AccessibilityNodeInfo c = n.getChild(k), f = c == null ? null : says(c, t, depth + 1); if (f != null) return f; } return null; }

    // ---- quick settings ----
    static final class Tile { String name; Boolean on; AccessibilityNodeInfo press; Rect box = new Rect(); boolean window; public String toString() { return name + on + box; } }
    static void walk(AccessibilityNodeInfo n, int depth, List<AccessibilityNodeInfo> to) { to.add(n); for (int k = 0; k < n.getChildCount() && depth < 40 && to.size() < 2000; k++) { AccessibilityNodeInfo c = n.getChild(k); if (c != null) walk(c, depth + 1, to); } }
    static boolean named(AccessibilityNodeInfo n, String id) { return str(n.getViewIdResourceName()).equals("com.android.systemui:id/" + id); }
    /** Everything that Android's own windows show now. */
    List<AccessibilityNodeInfo> system() { fresh(); List<AccessibilityNodeInfo> l = new ArrayList<>(); for (AccessibilityWindowInfo w : ui.getWindows()) { AccessibilityNodeInfo r = w.getRoot(); if (r != null && str(r.getPackageName()).equals("com.android.systemui")) walk(r, 0, l); } return l; }
    /** The switches on this page of the panel. Their second line, such as the name of the Wi-Fi network, is left out. */
    List<Tile> tiles() throws Exception {
        List<Tile> l = new ArrayList<>(); List<AccessibilityNodeInfo> nodes = system(); boolean open = false; for (AccessibilityNodeInfo n : nodes) open |= named(n, "tile_page") || named(n, "qs_edit_mode_button");
        if (!open) return l; // at first only a short row of them shows, which looks the same
        for (AccessibilityNodeInfo n : nodes) {
            Tile t = new Tile(); AccessibilityNodeInfo all = null;
            if (named(n, "tile_label")) { all = n; for (int k = 0; k < 4 && all != null && !all.isCheckable() && !all.isClickable(); k++) all = all.getParent(); if (all == null) continue; t.name = str(n.getText()); if (all.isCheckable()) t.press = all; } // up to Android 16
            else if (named(n, "tile_expandable")) { all = n; List<AccessibilityNodeInfo> in = new ArrayList<>(); walk(n, 0, in); String said = ""; t.name = ""; // from Android 17 on
                for (AccessibilityNodeInfo c : in) { if (t.name.isEmpty()) t.name = str(c.getText()); if (said.isEmpty()) said = str(c.getContentDescription()); if (c.isCheckable() && (t.press == null || named(c, "qs_tile_toggle_target"))) t.press = c; } if (t.name.isEmpty()) t.name = said.split(", ")[0]; }
            else continue;
            if (t.name.isEmpty() || !all.isVisibleToUser()) continue; all.getBoundsInScreen(t.box); if (!new Rect(0, 0, size.x, size.y).contains(t.box)) continue;
            if (t.press != null) t.on = t.press.isChecked(); else if (t.name.equals("Internet") && all.isClickable()) { t.name = "Wi-Fi"; t.window = true; t.press = all; t.on = run("cmd", "wifi", "status").startsWith("Wifi is enabled"); } // its switch is in a small window
            l.add(t);
        }
        return l;
    }
    /** The page once it has come to rest. */
    List<Tile> page() throws Exception { List<Tile> was = tiles(); long go = SystemClock.uptimeMillis(); boolean again = false; for (long end = go + 5000; SystemClock.uptimeMillis() < end; ) { SystemClock.sleep(200); List<Tile> now = tiles(); if (now.isEmpty() && !again && SystemClock.uptimeMillis() - go > 1200) { again = true; /* it was still closing */ run("cmd", "statusbar", "expand-settings"); } if (!now.isEmpty() && now.toString().equals(was.toString())) return now; was = now; } return was; }
    void tap(AccessibilityNodeInfo n) throws Refused { Rect r = new Rect(); n.getBoundsInScreen(r); Point p = new Point(r.centerX(), r.centerY()); touch(p, p, 60); }
    /** To the next page of the panel or the one before. False when there is none. */
    boolean turn(AccessibilityNodeInfo.AccessibilityAction way) { for (AccessibilityNodeInfo n : system()) if (named(n, "qs_pager")) { boolean y = n.getActionList().contains(way) && n.performAction(way.getId()); if (y) SystemClock.sleep(400); return y; } return false; }
    /** What the quick settings can switch and how it stands. With "set" and "on", switches that one and says how it stands then. */
    JSONObject quick(JSONObject q) throws Exception {
        String set = q.optString("set"), app = look().app; Map<String, Tile> seen = new LinkedHashMap<>(); Boolean now = null; boolean found = false; run("cmd", "statusbar", "expand-settings");
        try {
            page(); for (int k = 0; k < 6 && turn(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD); k++) ; // Android 17 opens the page that was open last
            for (int k = 0; k < 6 && !found; k++) {
                List<Tile> l = page(); boolean more = false; for (Tile t : l) { if (!seen.containsKey(t.name)) { more = true; seen.put(t.name, t); } } if (!more) break;
                for (Tile t : l) if (t.name.equals(set)) { if (t.on == null) throw new Refused("no_switch", set + " cannot be switched on or off there"); found = true; now = t.on == q.getBoolean("on") ? t.on : flip(t, q.getBoolean("on")); break; }
                if (found || !turn(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_FORWARD)) break;
            }
        } finally {
            for (AccessibilityNodeInfo n : system()) if (named(n, "done_button")) { key(KeyEvent.KEYCODE_BACK); break; } run("cmd", "statusbar", "collapse");
            for (long end = SystemClock.uptimeMillis() + 3000; SystemClock.uptimeMillis() < end && !look().app.equals(app); ) SystemClock.sleep(80);
        }
        if (seen.isEmpty()) throw new Refused("no_quick", "this phone's quick settings cannot be read"); if (!set.isEmpty() && !found) throw new Refused("no_switch", "there is no " + set + " in the quick settings");
        if (found) { settle(4000); return new JSONObject().put("on", now).put("screen", json(last)); }
        JSONArray r = new JSONArray(); for (Tile t : seen.values()) r.put(new JSONObject().put("name", t.name).put("on", t.on == null ? JSONObject.NULL : t.on)); return new JSONObject().put("tiles", r);
    }
    /** Tap it once, then see what came of it. */
    boolean flip(Tile t, boolean on) throws Exception {
        tap(t.press); boolean tapped = !t.window;
        for (long end = SystemClock.uptimeMillis() + 4500; SystemClock.uptimeMillis() < end; ) {
            SystemClock.sleep(150); if (!t.window) { for (Tile n : tiles()) if (n.name.equals(t.name) && n.on != null && n.on == on) { SystemClock.sleep(1000); for (Tile m : tiles()) if (m.name.equals(t.name) && m.on != null) return m.on; return on; } /* some spring back */ continue; }
            for (AccessibilityNodeInfo n : system()) if (named(n, "wifi_toggle")) { if (n.isChecked() == on) return on; if (!tapped) { SystemClock.sleep(400); if (n.refresh()) { tap(n); tapped = true; } } break; }
        }
        return !on;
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
    /** Keys one after the other, straight to Android's input service, which keeps their order by itself. The usual way, `send`, lets the window manager settle around every one of them, about 70 ms each time. Only the last is waited for. */
    void row(KeyEvent... keys) throws Exception {
        if (service == null) { Class<?> c; try { c = Class.forName("android.hardware.input.InputManagerGlobal"); } catch (ClassNotFoundException e) { c = Class.forName("android.hardware.input.InputManager"); } service = c.getMethod("getInstance").invoke(null); inject = c.getMethod("injectInputEvent", android.view.InputEvent.class, int.class); }
        Map<Integer, KeyEvent> held = new LinkedHashMap<>(); int k = 0;
        try { for (; k < keys.length; k++) { KeyEvent e = keys[k]; if (!(Boolean) inject.invoke(service, e, k == keys.length - 1 ? 2 : 0)) throw new Refused("input_refused", "Android did not accept the key"); if (e.getAction() == KeyEvent.ACTION_DOWN) held.put(e.getKeyCode(), e); else held.remove(e.getKeyCode()); } }
        finally { if (k < keys.length) for (KeyEvent e : held.values()) inject.invoke(service, KeyEvent.changeAction(e, KeyEvent.ACTION_UP), 0); } // none stays pressed
    }
    java.lang.reflect.Method inject;
    Object service;
    void send(android.view.InputEvent e) throws Refused { if (!ui.injectInputEvent(e, true)) throw new Refused("input_refused", "Android did not accept the touch or key"); }

    void start(String... more) throws Exception {
        List<String> a = new ArrayList<>(Arrays.asList("am", "start", "-W")); a.addAll(Arrays.asList(more));
        String o = run(a.toArray(new String[0]));
        // Aborted: nothing was opened. When too many pages of an app lie on each other, Android removes them all instead, and then there is room.
        if (o.contains("unknown error code 102")) o = run(a.toArray(new String[0]));
        if (o.contains("Error")) throw new Refused("not_opened", o.trim());
    }
    /** Runs one of Android's own commands. Arguments are passed as they are; there is no shell. */
    static String run(String... a) throws Exception {
        java.lang.Process p = new ProcessBuilder(a).redirectErrorStream(true).start(); p.getOutputStream().close();
        ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] b = new byte[4096]; for (int n; (n = p.getInputStream().read(b)) > 0; ) if (o.size() < 65536) o.write(b, 0, n);
        p.waitFor(); return o.toString("UTF-8");
    }
}
