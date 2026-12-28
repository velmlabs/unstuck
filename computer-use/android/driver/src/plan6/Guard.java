package plan6;

import java.util.*;
import org.json.*;

/** Notices when a step of the agent put on the screen what the person had copied. Of their text only hashes are kept, made with a secret key. plan6 stores them for the next driver. The same as guard.rs of the desktop driver. */
final class Guard {
    /** Something the screen says. `of` is the element it belongs to. `key` tells a text box from others, whatever is in it. */
    static final class Piece { final int of; final String text, key; final boolean edit; Piece(int of, String text, boolean edit, String key) { this.of = of; this.text = text; this.edit = edit; this.key = key; } }
    /** It does not say why: an outside agent could guess a text and learn that it was right. */
    static final String HIDDEN = "(hidden)";
    /** A text that is shorter shows up by chance, so it counts only in a text box that took exactly it, or when it has digits like a PIN. */
    static final int SHORT = 6;
    /** So many of its letters in a row are taken for it, when an app cuts or splits it. */
    static final int RUN = 24;
    /** Or so many, when all that something says is a part of it. */
    static final int LINE = 16;
    /** How long after its step a text may come up, while other steps follow, in milliseconds. */
    static final long LATE = 10_000;
    /** So long something stays hidden that nobody has seen to be gone, in seconds. */
    private static final long KEPT = 30 * 86_400;

    /** What was copied: the hash of all, and of each run of letters. */
    private final class Mark {
        final int length, run; final long whole, /** With its signs, and so for its beginnings, because a box can take only a part. */ exact; final Set<Long> cuts = new HashSet<>(); /** Without any punctuation, which apps change: how long, the hash, and those of its beginnings. */ int loose; long same; Set<Long> parts = new HashSet<>(); final Set<Long> runs = new HashSet<>(), starts = new HashSet<>(), bits = new HashSet<>(); final boolean digits, bare, /** A word such as "Jakarta", which many screens say by themselves. */ common;
        Mark(String t) {
            int[] l = letters(t); bare = l.length == 0; if (bare) l = signs(t); length = l.length; run = length < SHORT ? length : Math.max(SHORT, Math.min(RUN, length * 6 / 10)); whole = hash(l, 0, length);
            for (int k = 0; run > 0 && k + run <= length; k++) runs.add(hash(l, k, run)); for (int n = 4; n <= Math.min(RUN, length); n++) starts.add(hash(l, 0, n)); for (int k = 0; k + SHORT <= length; k++) bits.add(hash(l, k, SHORT));
            boolean d = false; for (int c : l) d |= Character.isDigit(c); digits = d; common = common(t);
            int[] s = strict(t); exact = hash(s); for (int n = 1; n <= Math.min(300, s.length); n++) cuts.add(hash(s, 0, n));
            int[] o = loose(t); loose = o.length; same = hash(o); parts = starts(o);
        }
        /** From the driver before this one. */
        Mark(long whole, JSONObject o) throws JSONException { this.whole = whole; length = o.getInt("long"); run = o.getInt("run"); if (length <= 0 || run <= 0) throw new JSONException("no length"); digits = o.getBoolean("digits"); bare = o.getBoolean("bare"); common = o.getBoolean("common"); exact = 0; runs.addAll(numbers(o.getString("runs"))); starts.addAll(numbers(o.getString("starts"))); bits.addAll(numbers(o.getString("bits"))); }
        JSONObject save() throws JSONException { return new JSONObject().put("long", length).put("run", run).put("digits", digits).put("bare", bare).put("common", common).put("runs", hex(runs)).put("starts", hex(starts)).put("bits", hex(bits)); }
        int[] of(String t) { return bare ? signs(t) : letters(t); }
        /** It counts wherever it comes up, not only in a text box that took exactly it. */
        boolean plain() { return !common && (length >= SHORT || length >= 4 && digits); }
    }
    /** One or two short words, written as words are. Codes and passwords mostly have digits, signs or capitals in the middle. */
    private static boolean common(String t) { return letters(t).length < LINE && t.trim().replaceAll("['’]", "").matches("[\\p{Lu}\\p{Ll}]\\p{Ll}*(?:[ -][\\p{Lu}\\p{Ll}]\\p{Ll}*)?"); }
    /** Something of theirs that a step brought up and that may still be there. */
    private static final class Seen { long id; Mark mark; /** The text boxes, and the hashes of what they held before and with it. */ final Map<Long, long[]> keys = new HashMap<>(); long app; /** What else the screen said then, to know it again. */ Set<Long> place; long at; /** From a driver before this one. Then it counts only in its own app: what other apps say may be the person's. */ boolean old; }
    /** A step that could bring it up, and what the screen said before. */
    private static final class Watch {
        long id, app, since = clock(), at = now(); Mark mark; /** The text could be seen already. */ boolean says; Map<Long, Integer> had, runs = new HashMap<>(); final Set<Long> lines = new HashSet<>(); final List<Held> boxes = new ArrayList<>(); Set<Long> place;
        boolean old, /** Somebody looked when the time was over. */ over, /** By then another app was in front, so it is looked for when its own is back. */ away;
        boolean done() { return clock() - since >= LATE; }
    }
    /** A text box before a step: which, the hash of what it held, how often it held all of the copied text, and in this driver also the letters. */
    private static final class Held { long key, hash; int times; int[] text; }

    private long key0, key1, made = new java.security.SecureRandom().nextLong(), number = Long.MIN_VALUE, /** The app that was in front last. */ here; private Mark theirs; private Watch watch; private Long lent;
    private final Set<Long> past = new HashSet<>(); private final ArrayDeque<int[]> wrote = new ArrayDeque<>(); private final List<Seen> seen = new ArrayList<>();
    /** Steps before this goal, or of the driver before. What they bring up is hidden, but is not this goal's doing. */
    private List<Watch> late = new ArrayList<>();
    /** Texts that plan6 has already. */
    private Set<Long> told = new HashSet<>();
    /** A step brought it up, and nobody has dealt with that yet. */
    boolean came;
    /** Something changed that the next driver has to know. */
    boolean news;
    Guard() { java.security.SecureRandom r = new java.security.SecureRandom(); key0 = r.nextLong(); key1 = r.nextLong(); }

    static long clock() { return System.nanoTime() / 1_000_000; }
    static long now() { return System.currentTimeMillis() / 1000; }
    /** Numbers as one text. */
    static String hex(Iterable<Long> l) { StringBuilder b = new StringBuilder(); for (long n : l) { String h = Long.toHexString(n); for (int k = h.length(); k < 16; k++) b.append('0'); b.append(h); } return b.toString(); }
    static List<Long> numbers(String t) throws JSONException {
        if (t.length() % 16 != 0) throw new JSONException("no numbers"); List<Long> out = new ArrayList<>(); for (int k = 0; k < t.length(); k += 16) { long n = 0; for (int j = k; j < k + 16; j++) { int d = Character.digit(t.charAt(j), 16); if (d < 0) throw new JSONException("no number"); n = n << 4 | d; } out.add(n); } return out;
    }
    private static long one(String t) throws JSONException { List<Long> l = numbers(t); if (l.size() != 1) throw new JSONException("not one number"); return l.get(0); }
    /** Each number as often as it counts. */
    private static String many(Map<Long, Integer> m) { List<Long> l = new ArrayList<>(); for (Map.Entry<Long, Integer> e : m.entrySet()) for (int k = 0; k < e.getValue(); k++) l.add(e.getKey()); return hex(l); }
    private static Map<Long, Integer> count(Iterable<Long> l) { Map<Long, Integer> m = new HashMap<>(); for (long h : l) m.merge(h, 1, Integer::sum); return m; }

    /** SipHash-2-4, the same as in guard.rs: each letter counts four bytes. */
    private long hash(int[] l, int from, int n) {
        long[] v = {key0 ^ 0x736f6d6570736575L, key1 ^ 0x646f72616e646f6dL, key0 ^ 0x6c7967656e657261L, key1 ^ 0x7465646279746573L}; int k = 0;
        for (; k + 1 < n; k += 2) mix(v, l[from + k] & 0xffffffffL | (long) l[from + k + 1] << 32); mix(v, (long) n * 4 << 56 | (k < n ? l[from + k] & 0xffffffffL : 0)); v[2] ^= 0xff; for (int r = 0; r < 4; r++) round(v); return v[0] ^ v[1] ^ v[2] ^ v[3];
    }
    private static void mix(long[] v, long m) { v[3] ^= m; round(v); round(v); v[0] ^= m; }
    private static void round(long[] v) {
        v[0] += v[1]; v[1] = Long.rotateLeft(v[1], 13) ^ v[0]; v[0] = Long.rotateLeft(v[0], 32); v[2] += v[3]; v[3] = Long.rotateLeft(v[3], 16) ^ v[2];
        v[0] += v[3]; v[3] = Long.rotateLeft(v[3], 21) ^ v[0]; v[2] += v[1]; v[1] = Long.rotateLeft(v[1], 17) ^ v[2]; v[2] = Long.rotateLeft(v[2], 32);
    }
    /** The hash of each beginning, for as many letters as a limit could leave. */
    private Set<Long> starts(int[] l) {
        Set<Long> out = new HashSet<>(); long[] v = {key0 ^ 0x736f6d6570736575L, key1 ^ 0x646f72616e646f6dL, key0 ^ 0x6c7967656e657261L, key1 ^ 0x7465646279746573L};
        for (int n = 1; n <= Math.min(l.length, 100_000); n++) {
            if (n % 2 == 0) mix(v, l[n - 2] & 0xffffffffL | (long) l[n - 1] << 32);
            long[] w = v.clone(); mix(w, (long) n * 4 << 56 | (n % 2 == 1 ? l[n - 1] & 0xffffffffL : 0)); w[2] ^= 0xff; for (int r = 0; r < 4; r++) round(w); out.add(w[0] ^ w[1] ^ w[2] ^ w[3]);
        }
        return out;
    }
    private long hash(int[] l) { return hash(l, 0, l.length); }
    private long hash(String t) { return hash(t.codePoints().toArray()); }
    long letterHash(String t) { int[] l = letters(t); return hash(l.length == 0 ? signs(t) : l); }
    private long piece(Piece p) { return hash((p.edit ? "1" : "0") + p.text); }
    /** How to know a screen again: by its words that are not in text boxes, and its boxes. Without what is hidden there. */
    private Set<Long> place(List<Piece> l, Set<Integer> but) { Set<Long> s = new TreeSet<>(); for (Piece p : l) if (p.edit) s.add(hash("box " + p.key)); else if (!p.text.isEmpty() && !but.contains(p.of)) s.add(hash("0" + p.text)); return s; }
    /** It is the same screen, or nearly, and has all these boxes. Something can also just be scrolled away. */
    private boolean same(Set<Long> place, Collection<Long> boxes, List<Piece> l) {
        Set<Long> now = place(l, Collections.emptySet()), there = new HashSet<>(); for (Piece p : l) if (p.edit) there.add(hash(p.key)); if (place.isEmpty() || !there.containsAll(boxes)) return false;
        int n = 0; for (long h : place) if (now.contains(h)) n++; return n * 10 >= place.size() * 9;
    }
    /** Only letters and digits, so that another way of writing it makes no difference. */
    static int[] letters(String t) { return t.codePoints().filter(Character::isLetterOrDigit).map(Character::toLowerCase).toArray(); }
    /** For what has no letters, such as an emoji. */
    static int[] signs(String t) { return t.codePoints().filter(c -> !Character.isWhitespace(c)).toArray(); }

    /** With all signs, only without spaces and dashes, which apps add by themselves. */
    private static int[] strict(String t) { return t.codePoints().filter(c -> !Character.isWhitespace(c) && c != '-').map(Character::toLowerCase).toArray(); }
    /** Only what no app changes when it takes a text: curly quotes, dashes, dots and commas in numbers, and spaces are left out, an emoji is not. */
    static int[] loose(String t) { return t.codePoints().filter(c -> !(Character.isWhitespace(c) || Character.isSpaceChar(c) || c > 32 && c < 127 && !Character.isLetterOrDigit(c) || c >= 0x2000 && c <= 0x206f || c >= 0x3000 && c <= 0x303f || c == 0xfe0f || c == 0xfeff || "«»¿¡´".indexOf(c) >= 0)).map(Character::toLowerCase).toArray(); }
    /** Where `b` differs from `a`: from here to there. */
    private static int[] differ(int[] a, int[] b) { int most = Math.min(a.length, b.length), from = 0, end = 0; while (from < most && a[from] == b[from]) from++; while (end < most - from && a[a.length - 1 - end] == b[b.length - 1 - end]) end++; return new int[]{from, b.length - end}; }
    /** All that is new in `b` belongs to it. It can begin and end with the same letters as what it replaced, so it is looked for over those too. The end of `a` may be cut off, because the box is full. */
    private boolean all(Mark m, int[] a, int[] b) {
        int[] d = differ(a, b); int from = d[0], to = d[1], few = Math.min(4, m.loose), tries = 0; if (m.loose == 0) return false;
        for (int s = from; s >= Math.max(0, from - m.loose) && tries < 20 + 300_000 / m.loose; s--) {
            if (s + few <= b.length && !m.parts.contains(hash(b, s, few))) continue; tries++; int end = s + m.loose;
            if (end <= b.length && hash(b, s, m.loose) == m.same && (end >= to || b.length - end <= a.length - s && Arrays.equals(a, s, s + b.length - end, b, end, b.length))) return true;
            if (to > from && (s == from || to - s >= 4) && to - s < m.loose && m.parts.contains(hash(b, s, to - s))) return true;
        }
        return false;
    }
    /** Where what was found last was put into these text boxes: for each the place and the length. null when anything else changed there too, which is a person's. */
    List<int[]> put(List<String> old, List<String> now) {
        if (seen.isEmpty()) return null; Mark m = seen.get(seen.size() - 1).mark; List<int[]> out = new ArrayList<>(); StringBuilder all = new StringBuilder(); boolean each = true;
        for (int k = 0; k < old.size(); k++) {
            String a = old.get(k), b = now.get(k); int most = Math.min(a.length(), b.length()), from = 0, end = 0; while (from < most && a.charAt(from) == b.charAt(from)) from++; while (end < most && a.charAt(a.length() - 1 - end) == b.charAt(b.length() - 1 - end)) end++;
            // The same letters next to it can make the place unclear, so each is tried. Without one it took the place of what was marked.
            int more = b.length() - a.length(); int[] at = null; if (more > 0) for (int f = Math.max(0, a.length() - end); f <= from && at == null; f++) if (is(m, b.substring(f, f + more))) at = new int[]{f, more};
            int[] wide = {from, b.length() - Math.min(end, most - from) - from}; String in = b.substring(wide[0], wide[0] + wide[1]); all.append(in); if (at == null && is(m, in)) at = wide; each &= at != null || all(m, loose(a), loose(b)); out.add(at == null ? wide : at);
        }
        return each || hash(strict(all.toString())) == m.exact || m.loose > 0 && hash(loose(all.toString())) == m.same ? out : null;
    }
    private boolean is(Mark m, String t) { int[] l = strict(t); return l.length > 0 && (hash(l) == m.exact || l.length <= 300 && m.cuts.contains(hash(l))); }

    /** Whether what they copied has to be read again. */
    boolean unknown(long n) { return n < 0 || n != number; }
    /** What is in the clipboard and not from the agent. null: nothing, or it cannot be read, which then nobody can paste either. */
    void theirs(long n, String t) { number = n; theirs = t == null ? null : new Mark(t); if (theirs != null && theirs.length == 0) theirs = null; if (theirs != null) past.add(theirs.whole); }
    /** The same text as something of theirs since this began. */
    boolean wasTheirs(String t) { return past.contains(letterHash(t)); }
    /** The agent knows this text already. */
    void wrote(String t) { if (wrote.size() == 50) wrote.removeFirst(); wrote.add(letters(t)); }
    /** They allowed what they copied last to be used. */
    void lend() { lent = theirs == null ? null : theirs.whole; watch = null; came = false; news = true; if (lent != null) { seen.removeIf(s -> s.mark.whole == lent); late.removeIf(w -> w.mark.whole == lent); } }
    /** A new goal. What was already found stays hidden, and so does what the last step still brings up. */
    void over() { if (watch != null && !watch.over) later(watch); watch = null; news = true; came = false; lent = null; wrote.clear(); }
    /** The last step in each app is enough: the screen before it was looked at. */
    private void later(Watch w) { late.removeIf(o -> !o.old && o.app == w.app && o.mark.whole == w.mark.whole); late.add(w); }
    /** The step was taken back, and all that still holds it did so before. That was no secret then. */
    void undone() { if (!seen.isEmpty()) seen.remove(seen.size() - 1); news = true; }
    /** Whether a step could still bring something up in the app in front. */
    boolean open() { boolean o = watch != null; for (Watch w : late) o |= !w.old && w.app == here; return o; }
    /** A person uses the app in front through us, and what they put in is not hidden. */
    void free() { if (!open()) return; watch = null; late.removeIf(w -> !w.old && w.app == here); news = true; }
    /** Before a step: from now on it must not come up. */
    void before(List<Piece> now, String app) {
        Mark m = theirs; if (m != null && lent != null && lent == m.whole) m = null; if (m != null) for (int[] w : wrote) for (int k = 0; m != null && k + m.length <= w.length; k++) if (hash(w, k, m.length) == m.whole) m = null;
        // What the step before brings up late is still not for the agent, also in the app that it was in.
        long a = hash(app); Watch w = watch; if (w != null && !w.over && (w.app != a || m == null || m.whole != w.mark.whole)) later(w); watch = null; news = true; if (m == null) return;
        w = new Watch(); w.id = ++made; w.app = a; w.mark = m; List<Long> all = new ArrayList<>(); for (Piece p : now) {
            all.add(piece(p)); int[] l = m.of(p.text); if (l.length >= LINE) w.lines.add(hash(l)); w.says |= !m.plain() && !m.digits && !m.bare && says(m, p);
            if (p.edit) { Held h = new Held(); h.key = hash(p.key); h.hash = hash(l); h.times = times(m, l).size(); h.text = l; w.boxes.add(h); }
        }
        w.had = count(all); if (m.plain()) w.runs = count(m, now); w.place = place(now, Collections.emptySet()); watch = w;
    }
    /** Where all of it begins in these letters. */
    private List<Integer> times(Mark m, int[] l) { List<Integer> out = new ArrayList<>(); for (int k = 0; k + m.length <= l.length; k++) if (hash(l, k, m.length) == m.whole) out.add(k); return out; }
    /** Before a step that brings up nothing itself. What the one before did can still come. */
    void other() { if (watch != null && watch.over) watch = null; }
    /** How long until somebody has to look whether a step brought it up late, in milliseconds. -1 when nothing is open. */
    long due() { long t = -1; List<Watch> l = new ArrayList<>(late); if (watch != null) l.add(watch); for (Watch w : l) if (!w.old && !w.over && !w.away) { long d = Math.max(0, w.since + LATE + 100 - clock()); t = t < 0 ? d : Math.min(t, d); } return t; }
    /** All that the next driver has to know, and nothing that anyone could read. Texts that were given before are left out. */
    JSONObject save() throws JSONException {
        news = false; List<Watch> open = new ArrayList<>(late); if (watch != null && !watch.over) open.add(0, watch); Map<Long, Mark> marks = new HashMap<>(); for (Seen s : seen) marks.put(s.mark.whole, s.mark); for (Watch w : open) marks.put(w.mark.whole, w.mark);
        JSONObject fresh = new JSONObject(); for (Mark m : marks.values()) if (!told.contains(m.whole)) fresh.put(hex(List.of(m.whole)), m.save()); told = new HashSet<>(marks.keySet()); JSONArray list = new JSONArray();
        for (Seen s : seen) { List<Long> k = new ArrayList<>(); for (Map.Entry<Long, long[]> e : s.keys.entrySet()) { k.add(e.getKey()); k.add(e.getValue()[0]); k.add(e.getValue()[1]); } list.put(entry(s.id, s.mark, s.app, s.at, s.place).put("keys", hex(k))); }
        for (Watch w : open) { List<Long> b = new ArrayList<>(); for (Held h : w.boxes) { b.add(h.key); b.add(h.hash); b.add((long) h.times); } list.put(entry(w.id, w.mark, w.app, w.at, w.place).put("late", new JSONObject().put("says", w.says).put("had", many(w.had)).put("runs", many(w.runs)).put("lines", hex(w.lines)).put("boxes", hex(b)))); }
        return new JSONObject().put("list", list).put("new", fresh);
    }
    private static JSONObject entry(long id, Mark m, long app, long at, Set<Long> place) throws JSONException { return new JSONObject().put("id", hex(List.of(id))).put("mark", hex(List.of(m.whole))).put("app", hex(List.of(app))).put("at", at).put("place", hex(place)); }
    /** A guard with what the driver before this one knew. It throws when that cannot be read. */
    static Guard load(String key, JSONObject v) throws JSONException {
        Guard g = new Guard(); List<Long> k = numbers(key); if (k.size() != 2) throw new JSONException("no key"); g.key0 = k.get(0); g.key1 = k.get(1); g.news = true; if (v == null) return g;
        Map<Long, Mark> marks = new HashMap<>(); JSONObject n = v.getJSONObject("new"); for (Iterator<String> i = n.keys(); i.hasNext(); ) { String h = i.next(); Mark m = g.new Mark(one(h), n.getJSONObject(h)); marks.put(m.whole, m); g.told.add(m.whole); }
        JSONArray l = v.getJSONArray("list"); for (int i = 0; i < l.length(); i++) {
            JSONObject e = l.getJSONObject(i); long id = one(e.getString("id")), app = one(e.getString("app")), at = e.getLong("at"); Mark m = marks.get(one(e.getString("mark"))); if (m == null) throw new JSONException("no such text"); Set<Long> place = new TreeSet<>(numbers(e.getString("place"))); if (now() - at > KEPT) continue;
            if (!e.has("late")) { Seen s = new Seen(); s.id = id; s.app = app; s.at = at; s.mark = m; s.place = place; s.old = true; List<Long> b = numbers(e.getString("keys")); if (b.size() % 3 != 0) throw new JSONException("no boxes"); for (int j = 0; j < b.size(); j += 3) s.keys.put(b.get(j), new long[]{b.get(j + 1), b.get(j + 2)}); g.seen.add(s); continue; }
            JSONObject o = e.getJSONObject("late"); Watch w = new Watch(); w.id = id; w.app = app; w.at = at; w.mark = m; w.place = place; w.old = true; w.says = o.getBoolean("says"); w.had = count(numbers(o.getString("had"))); w.runs = count(numbers(o.getString("runs"))); w.lines.addAll(numbers(o.getString("lines")));
            List<Long> b = numbers(o.getString("boxes")); if (b.size() % 3 != 0) throw new JSONException("no boxes"); for (int j = 0; j < b.size(); j += 3) { Held h = new Held(); h.key = b.get(j); h.hash = b.get(j + 1); h.times = (int) (long) b.get(j + 2); if (h.hash == g.hash(new int[0])) h.text = new int[0]; w.boxes.add(h); } g.late.add(w);
        }
        return g;
    }
    /** The elements that hold it now. */
    Set<Integer> look(List<Piece> now, String app) {
        long front = here = hash(app); Watch w = watch;
        if (w != null) {
            Set<Integer> hit = come(w, now); boolean done = w.done();
            if (!hit.isEmpty()) { came = news = true; watch = null; late.removeIf(o -> o.mark.whole == w.mark.whole && (o.app == w.app || o.app == front)); seen.add(found(w, hit, now)); }
            else if (done && w.app != here) { news = true; watch = null; later(w); } else { news |= done && !w.over; w.over |= done; }
        }
        List<Watch> open = late; late = new ArrayList<>(); for (Watch o : open) {
            boolean done = o.done(); if (o.app != here && (o.old || done)) { o.away = true; late.add(o); continue; }
            Set<Integer> hit = come(o, now); List<Long> boxes = new ArrayList<>(); for (Held h : o.boxes) boxes.add(h.key); if (!hit.isEmpty()) { news = true; seen.add(0, found(o, hit, now)); } else if (done && same(o.place, boxes, now)) news = true; else { o.away |= done; late.add(o); }
        }
        // It is gone only when the box where it was no longer has it. Elsewhere it may just be out of sight.
        Set<Integer> out = new HashSet<>(); long t = now(); for (Iterator<Seen> i = seen.iterator(); i.hasNext(); ) {
            Seen s = i.next(); if (s.old && s.app != here) continue; Set<Integer> hit = there(s, now); out.addAll(hit);
            if (!hit.isEmpty()) { if (t - s.at > 86_400) { s.at = t; news = true; } } else if (s.app == here && !s.keys.isEmpty() && same(s.place, s.keys.keySet(), now)) { i.remove(); news = true; }
        }
        return out;
    }
    private Seen found(Watch w, Set<Integer> hit, List<Piece> now) {
        Seen s = new Seen(); s.id = w.id; s.mark = w.mark; s.app = here; s.at = now(); s.old = w.old; s.place = place(now, hit);
        for (Piece p : now) if (p.edit && hit.contains(p.of)) { long k = hash(p.key), was = hash(new int[0]); for (Held h : w.boxes) if (h.key == k) { was = h.hash; break; } s.keys.put(k, new long[]{was, hash(w.mark.of(p.text))}); } return s;
    }
    /** All runs of these pieces that belong to it: first of the text boxes alone, because a code can be split over some of them, then of everything. */
    private List<Object[]> runs(Mark m, List<Piece> l) {
        List<Object[]> out = new ArrayList<>(); if (m.run == 0) return out;
        for (int go = 0; go < 2; go++) {
            int n = 0; List<int[]> parts = new ArrayList<>(); List<Integer> whose = new ArrayList<>(); for (Piece p : l) if (p.edit || go == 1) { int[] t = m.of(p.text); parts.add(t); whose.add(p.of); n += t.length; }
            int[] c = new int[n], of = new int[n]; n = 0; for (int k = 0; k < parts.size(); k++) for (int x : parts.get(k)) { c[n] = x; of[n++] = whose.get(k); }
            for (int k = 0; k + m.run <= n; k++) { long h = hash(c, k, m.run); if (m.runs.contains(h)) { Set<Integer> o = new HashSet<>(); for (int j = k; j < k + m.run; j++) o.add(of[j]); out.add(new Object[]{h, o}); } }
        }
        return out;
    }
    private Map<Long, Integer> count(Mark m, List<Piece> l) { Map<Long, Integer> n = new HashMap<>(); for (Object[] r : runs(m, l)) n.merge((Long) r[0], 1, Integer::sum); return n; }
    /** A short word that could be seen before the step is no secret: the agent may have put it in itself, by a suggestion. */
    private boolean says(Mark m, Piece p) {
        int[] last = {}; for (String w : p.text.split("[^\\p{L}\\p{N}'’]+")) { int[] l = letters(w); if (l.length == 0) continue; int[] both = Arrays.copyOf(last, last.length + l.length); System.arraycopy(l, 0, both, last.length, l.length); if (hash(l) == m.whole || hash(both) == m.whole) return true; last = l; } return false;
    }
    @SuppressWarnings("unchecked") private Set<Integer> come(Watch was, List<Piece> now) {
        Mark m = was.mark; Set<Integer> out = new HashSet<>(); if (was.says) return out;
        Map<Long, Integer> had = new HashMap<>(was.had); List<Piece> fresh = new ArrayList<>(); for (Piece p : now) if (!p.text.isEmpty() && had.merge(piece(p), -1, Integer::sum) < 0) fresh.add(p);
        if (m.plain()) { List<Object[]> hits = runs(m, fresh); if (!hits.isEmpty()) { Map<Long, Integer> b = count(m, now); for (Object[] h : hits) if (Math.max(1, b.getOrDefault(h[0], 0)) > was.runs.getOrDefault(h[0], 0)) out.addAll((Set<Integer>) h[1]); } }
        // Exactly it, put into a text box, or spread over several.
        Map<Long, Integer> nth = new HashMap<>(); List<Integer> boxes = new ArrayList<>(); int[] all = {};
        for (Piece p : now) if (p.edit) {
            long key = hash(p.key); int k = nth.merge(key, 1, Integer::sum); Held old = null; for (Held o : was.boxes) if (o.key == key && --k == 0) { old = o; break; } int[] w = m.of(p.text); if (w.length == 0 || old != null && old.hash == hash(w)) continue;
            // A driver before this one did not say what the box held, only how often it held this text.
            int[] d = w; if (old != null && old.text != null) { int[] e = differ(old.text, w); d = Arrays.copyOfRange(w, e[0], e[1]); } else if (old != null) { List<Integer> at = times(m, w); if (at.size() > old.times) d = Arrays.copyOfRange(w, at.get(old.times), at.get(old.times) + m.length); }
            // What it took the place of can begin or end with the same letters.
            if (d.length > 0 && !m.plain() && old != null && old.text != null) { int[] e = differ(old.text, w); for (int s = Math.max(0, e[1] - m.length); s <= e[0] && s + m.length <= w.length; s++) if (hash(w, s, m.length) == m.whole) { d = Arrays.copyOfRange(w, s, s + m.length); break; } }
            for (int[] x : new int[][]{d, w}) if (x.length == m.length && hash(x) == m.whole || m.length >= SHORT && !m.common && m.starts.contains(hash(x))) out.add(p.of);
            int n = all.length; all = Arrays.copyOf(all, n + d.length); System.arraycopy(d, 0, all, n, d.length); boxes.add(p.of);
        }
        if (all.length == m.length && hash(all) == m.whole) out.addAll(boxes);
        boolean line = !out.isEmpty(); for (Piece p : fresh) if (!line && m.of(p.text).length >= LINE && line(m, p)) line = !was.lines.contains(hash(m.of(p.text)));
        if (line) for (Piece p : fresh) if (line(m, p)) out.add(p.of); return out;
    }
    /** A line of it. Fewer letters could be anything. */
    private boolean line(Mark m, Piece p) { int[] l = m.of(p.text); if (l.length < 2 * SHORT) return false; for (int k = 0; k + SHORT <= l.length; k++) if (!m.bits.contains(hash(l, k, SHORT))) return false; return true; }
    /** Where it still is. */
    @SuppressWarnings("unchecked") private Set<Integer> there(Seen s, List<Piece> now) {
        Mark m = s.mark; Set<Integer> out = new HashSet<>(); if (m.plain()) for (Object[] r : runs(m, now)) out.addAll((Set<Integer>) r[1]);
        for (Piece p : now) { long[] old = p.edit ? s.keys.get(hash(p.key)) : null; int[] l = m.of(p.text); long h = hash(l); if (m.plain() ? line(m, p) || old != null && m.starts.contains(h) : old != null && !p.text.isEmpty() && h != old[0] && (h == old[1] || !times(m, l).isEmpty())) out.add(p.of); } return out;
    }
}
