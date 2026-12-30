package plan6;

import java.util.*;
import org.json.*;

/** Notices when a step of the agent put on the screen what the person had copied. Hashes of their text stay in the memory of this driver. What plan6 stores for the next one says only where such a text is: the app, the page and the text box, and how many letters from where. Of what the text says it only tells whether it has a digit. The same as guard.rs of the desktop driver. */
final class Guard {
    /** Something the screen says. `of` is the element it belongs to. `key` tells a text box from others, whatever is in it. Of the title of a web page it is TITLE. */
    static final String TITLE = "title";
    /** Lower-case words, as plan6 itself makes them in core/src/rules.rs: "verifyYourIdentity" and "Verify your identity!" are the same. */
    static List<String> plain(String s) {
        List<String> out = new ArrayList<>(); StringBuilder w = new StringBuilder(); boolean small = false;
        for (int c : s.codePoints().filter(c -> c != '\'' && c != '\u2019').toArray()) {
            int k = Character.getType(c); boolean in = Character.isAlphabetic(c) || k == Character.DECIMAL_DIGIT_NUMBER || k == Character.LETTER_NUMBER || k == Character.OTHER_NUMBER;
            if (!in || small && Character.isUpperCase(c)) { if (w.length() > 0) out.add(w.toString()); w.setLength(0); }
            if (in) w.append(new String(Character.toChars(c)).toLowerCase(Locale.ROOT)); small = Character.isLowerCase(c);
        }
        if (w.length() > 0) out.add(w.toString()); return out;
    }
    /** The words that only the owner may deal with or that need their yes, from the settings, and phrases that hold one but are harmless. Hiding a text must not switch these rules off, so it is searched here. Null until plan6 has said them; then everything hidden counts. */
    static final class Stops {
        final List<List<String>> all, harmless; Stops(List<String> l) { this(l, List.of()); } Stops(List<String> l, List<String> but) { all = l == null ? null : words(l); harmless = words(but); }
        private static List<List<String>> words(List<String> l) { List<List<String>> r = new ArrayList<>(); for (String t : l) { List<String> p = plain(t); if (!p.isEmpty()) r.add(p); } return r; }
        boolean at(String t) {
            if (all == null) return true; List<String> w = plain(t);
            for (List<String> h : harmless) for (int i; (i = Collections.indexOfSubList(w, h)) >= 0; ) { w.subList(i, i + h.size()).clear(); w.add(i, ""); }
            for (List<String> p : all) if (Collections.indexOfSubList(w, p) >= 0) return true; return false;
        }
    }
    static final class Piece { final int of; final String text, key; final boolean edit; Piece(int of, String text, boolean edit, String key) { this.of = of; this.text = text; this.edit = edit; this.key = key; } }
    /** It does not say why: an outside agent could guess a text and learn that it was right. */
    static final String HIDDEN = "(hidden)";
    /** A text that is shorter shows up by chance, so it counts only in a text box that took exactly it, or when it has digits like a PIN. */
    static final int SHORT = 6;
    /** So many of its letters in a row are taken for it, when an app cuts or splits it. */
    static final int RUN = 24;
    /** Or so many, when all that something says is a part of it. */
    static final int LINE = 16;
    /** A text that is shorter, such as a year or a PIN, is on other pages too, so once they were asked about it, it is hidden only in the box and on the page where it came up. */
    static final int BRIEF = 8;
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
        int[] of(String t) { return Guard.of(t, bare); }
        boolean brief() { return plain() && length < BRIEF; }
        /** It counts wherever it comes up, not only in a text box that took exactly it. */
        boolean plain() { return !common && (length >= SHORT || length >= 4 && digits); }
    }
    /** One or two short words, written as words are. Codes and passwords mostly have digits, signs or capitals in the middle. */
    private static boolean common(String t) { return letters(t).length < LINE && t.trim().replaceAll("['’]", "").matches("[\\p{Lu}\\p{Ll}]\\p{Ll}*(?:[ -][\\p{Lu}\\p{Ll}]\\p{Ll}*)?"); }
    /** A text box that holds it. */
    private static final class Holds { /** The hash of what it held before, if that is known. It could be a secret too, so only how many letters it was is stored. */ long was; boolean known; int had; /** The hash of what it held with it. */ long with; /** Letters in it: from where, how many, and how many follow. None when that is not known. */ int[] spot = {0, 0, 0}; Holds copy() { Holds h = new Holds(); h.was = was; h.known = known; h.had = had; h.with = with; h.spot = spot; return h; } }
    /** Something of theirs that a step brought up and that may still be there. */
    private static final class Seen { long id; /** They were asked about it and want it hidden. */ boolean asked; /** null: a driver before this one hid it, and this one does not know yet what it says. */ Mark mark; int length; boolean bare, /** It has a digit, and every place holds all of it. */ digits; /** What the system calls the copy that it came from, or 0. */ long copy; /** What stands where it was, which may be it: the box, or 0 outside of boxes, and the hash of what that held. */ List<Object[]> guess = new ArrayList<>(); /** Its boxes that were empty on another page: what is typed there is not it. */ Map<Long, Set<Long>> blank = new HashMap<>(); Map<Long, Holds> keys = new TreeMap<>(); /** Where it is outside of text boxes. */ List<int[]> loose = new ArrayList<>(); long app; /** What else the screen said then, to know it again, and what of that may be stored. */ Set<Long> place, said, /** The page as it was when it was seen there last, which may have scrolled. */ last = Set.of(); /** Its title. */ long title; long at; /** From a driver before this one. Then it counts only in its own app: what other apps say may be the person's. */ boolean old;
        boolean sure() { if (mark == null) return digits; if (!mark.digits) return false; for (int[] o : loose) if (o[1] < mark.length) return false; for (Holds h : keys.values()) if (h.spot[1] < mark.length) return false; return true; }
    }
    /** A step that could bring it up, and what the screen said before. */
    private static final class Watch {
        long id, app, copy, since = clock(), at = now(); Mark mark; /** The text could be seen already. */ boolean says; Map<Long, Integer> had, runs = new HashMap<>(); final Set<Long> lines = new HashSet<>(); final List<Held> boxes = new ArrayList<>(); Set<Long> place, said; long title; /** How many texts that could be it were there, and must not be stored. */ int like;
        /** Somebody looked when the time was over. */ boolean over, /** By then another app was in front, so it is looked for when its own is back. */ away;
        boolean done() { return clock() - since >= LATE; }
    }
    /** A text box before a step: which, the hash of what it held, and its letters. */
    private static final class Held { long key, hash; int[] text; /** Theirs was in it already. */ boolean has; }
    /** The last step of a driver before this one, which may have brought something up after its end. `boxes`: which, how many letters it held, and 1 if theirs was among them, or the hash of them if an older plan6 stored that. */
    private static final class Left { boolean asked; long id, app, at, copy; Mark mark; int length, like; boolean bare, digits, /** Somebody looked when the time was over, but at another page. */ away; Set<Long> said; List<long[]> boxes = new ArrayList<>(); List<Long> keys() { List<Long> l = new ArrayList<>(); for (long[] b : boxes) l.add(b[0]); return l; } }
    /** How many letters there were is not known. */
    private static final long MANY = -1;

    private long key0, key1, made = new java.security.SecureRandom().nextLong(), number = Long.MIN_VALUE, /** The app that was in front last. */ here; private Mark theirs; private Watch watch; private Long lent; /** They said yes to this one. */ private Mark yes; /** What the system calls that copy, also for the next driver, or 0. It says nothing about the text. */ private long copy;
    private final Map<Long, Integer> past = new HashMap<>(); /** Those that came up once, so that they were asked. */ private final Set<Long> met = new HashSet<>(); private final ArrayDeque<int[]> wrote = new ArrayDeque<>(); private final List<Seen> seen = new ArrayList<>();
    /** Steps before this goal. What they bring up is hidden, but is not this goal's doing. */
    private List<Watch> late = new ArrayList<>();
    /** The same of the driver before. */
    private List<Left> left = new ArrayList<>();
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
    long hash(String t) { return hash(t.codePoints().toArray()); }
    long letterHash(String t) { int[] l = letters(t); return hash(l.length == 0 ? signs(t) : l); }
    private long piece(Piece p) { return hash((p.edit ? "1" : "0") + p.text); }
    /** How to know a screen again: by its words that are not in text boxes, and its boxes. Without what is hidden there. */
    private Set<Long> place(List<Piece> l, Set<Integer> but) { Set<Long> s = new TreeSet<>(); for (Piece p : l) if (p.edit) s.add(hash("box " + p.key)); else if (!p.text.isEmpty() && !but.contains(p.of)) s.add(hash("0" + p.text)); return s; }
    /** It is the same screen, or nearly, and has all these boxes. Something can also just be scrolled away. */
    private boolean same(Set<Long> place, Collection<Long> boxes, List<Piece> l) {
        Set<Long> now = place(l, Collections.emptySet()), there = new HashSet<>(); for (Piece p : l) if (p.edit) there.add(hash(p.key)); if (place.isEmpty() && boxes.isEmpty() || !there.containsAll(boxes)) return false;
        int n = 0; for (long h : place) if (now.contains(h)) n++; return n * 10 >= place.size() * 9;
    }
    /** Only letters and digits, so that another way of writing it makes no difference. */
    static int[] letters(String t) { return t.codePoints().filter(Character::isLetterOrDigit).map(Character::toLowerCase).toArray(); }
    /** For what has no letters, such as an emoji. */
    static int[] signs(String t) { return t.codePoints().filter(c -> !Character.isWhitespace(c)).toArray(); }

    private static int[] of(String t, boolean bare) { return bare ? signs(t) : letters(t); }
    private static boolean digits(String t) { return t.codePoints().anyMatch(Character::isDigit); }
    /** So many letters could be all of it, with others around it. Ordinary words are not it when it has a digit; when it has none, only the length tells. */
    private static boolean fits(int length, boolean digit, boolean bare, String t) { int n = size(t, bare); return digit ? n >= length && digits(t) : n == length; }
    private static int size(String t, boolean bare) { return of(t, bare).length; }
    /** These letters of it, with all signs between them. */
    static String part(String t, boolean bare, int[] s) { StringBuilder b = new StringBuilder(); int k = 0; for (int c : t.codePoints().toArray()) { int n = size(new String(Character.toChars(c)), bare), a = k; k += n; if ((n > 0 ? a >= s[0] : a > s[0]) && a < s[0] + s[1]) b.appendCodePoint(c); } return b.toString(); }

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
        if (seen.isEmpty()) return null; Mark m = seen.get(seen.size() - 1).mark; if (m == null) return null; List<int[]> out = new ArrayList<>(); StringBuilder all = new StringBuilder(); boolean each = true;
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
    void theirs(long n, String t) { number = n; copy = 0; theirs = t == null ? null : new Mark(t); if (theirs != null && theirs.length == 0) theirs = null; if (theirs == null) return; past.put(theirs.whole, theirs.length); Mark m = theirs;
        for (Seen s : seen) if (s.mark == null && s.length == m.length && s.bare == m.bare) alike.put(m.whole, m); for (Left l : left) if (l.length == m.length && l.bare == m.bare) alike.put(m.whole, m); }
    /** What the system calls that copy. When a driver before this one saw the same copy, then this is the text, and nothing has to be guessed. */
    void named(long c) {
        copy = c; Mark m = theirs; if (c == 0 || m == null) return;
        for (Seen s : seen) if (s.mark == null && s.copy == c && s.length == m.length && s.bare == m.bare) { s.mark = m; met.add(m.whole); } for (Left l : left) if (l.copy == c && l.length == m.length && l.bare == m.bare) l.mark = m;
    }
    /** Those that are as long as something a driver before this one hid, so they may be it. */
    private final Map<Long, Mark> alike = new HashMap<>();
    /** Then the clipboard has to be read before the first look: it may still hold what a driver before this one hid. */
    boolean asks() { for (Seen s : seen) if (s.mark == null) return true; return !left.isEmpty(); }
    /** The same text as something of theirs since this began. */
    boolean wasTheirs(String t) { return past.containsKey(letterHash(t)); }
    /** The agent knows this text already. */
    void wrote(String t) { if (wrote.size() == 50) wrote.removeFirst(); wrote.add(letters(t)); }
    /** They allowed what they copied last to be used. */
    void lend() { yes = theirs; lent = theirs == null ? null : theirs.whole; watch = null; came = false; news = true; if (lent != null) { alike.remove(lent); seen.removeIf(s -> s.mark != null && s.mark.whole == lent); late.removeIf(w -> w.mark.whole == lent); left.removeIf(l -> l.mark != null && l.mark.whole == lent); } }
    /** A new goal. What was already found stays hidden, and so does what the last step still brings up. */
    void over() { if (watch != null && !watch.over) later(watch); watch = null; news = true; came = false; lent = null; yes = null; wrote.clear(); }
    /** The last step in each app is enough: the screen before it was looked at. */
    private void later(Watch w) { late.removeIf(o -> o.app == w.app && o.mark.whole == w.mark.whole); late.add(w); }
    /** The step was taken back, and all that still holds it did so before. That was no secret then. */
    void undone() { if (!seen.isEmpty()) seen.remove(seen.size() - 1); news = true; }
    /** Whether a step could still bring something up in the app in front. */
    boolean open() { boolean o = watch != null; for (Watch w : late) o |= w.app == here; return o; }
    /** A page in front says nothing to us, so having looked at it tells nothing. */
    boolean unread;
    /** Whether the app in front may show it, seen or not: nobody saw that it is gone. */
    boolean may() { if (open()) return true; for (Seen s : seen) if (s.app == here) return true; for (Left l : left) if (l.app == here) return true; return false; }
    /** A person uses the app in front through us, and what they put in is not hidden. */
    void free() { if (!open()) return; watch = null; late.removeIf(w -> w.app == here); news = true; }
    /** Before a step: from now on it must not come up. */
    void before(List<Piece> now, String app) {
        Mark m = theirs; if (m != null && lent != null && lent == m.whole) m = null; if (m != null) for (int[] w : wrote) for (int k = 0; m != null && k + m.length <= w.length; k++) if (hash(w, k, m.length) == m.whole) m = null;
        // What the step before brings up late is still not for the agent, also in the app that it was in.
        long a = hash(app); Watch w = watch; if (w != null && !w.over && (w.app != a || m == null || m.whole != w.mark.whole)) later(w); watch = null; news = true; if (m == null) return;
        w = new Watch(); w.id = ++made; w.app = a; w.copy = copy; w.mark = m; List<Long> all = new ArrayList<>(); for (Piece p : now) {
            all.add(piece(p)); int[] l = m.of(p.text); if (l.length >= LINE) w.lines.add(hash(l)); w.says |= !m.plain() && !m.digits && !m.bare && says(m, p);
            if (p.edit) { Held h = new Held(); h.key = hash(p.key); h.hash = hash(l); h.text = l; h.has = has(m, l); w.boxes.add(h); }
        }
        w.had = count(all); if (m.plain()) w.runs = count(m, now); w.place = place(now, Collections.emptySet()); w.title = title(now, Set.of()); w.said = new TreeSet<>(); w.like = said(m, now, Collections.emptySet(), w.said); watch = w;
    }
    /** Before a step that brings up nothing itself. What the one before did can still come. */
    void other() { if (watch != null && watch.over) watch = null; }
    /** How long until somebody has to look whether a step brought it up late, in milliseconds. -1 when nothing is open. */
    long due() { long t = -1; List<Watch> l = new ArrayList<>(late); if (watch != null) l.add(watch); for (Watch w : l) if (!w.over && !w.away) { long d = Math.max(0, w.since + LATE + 100 - clock()); t = t < 0 ? d : Math.min(t, d); } for (Left x : left) if (x.app == here && !x.away) { long d = Math.max(0, Math.min(LATE + 1000, (x.at + 1) * 1000 + LATE - now() * 1000)); t = t < 0 ? d : Math.min(t, d); } return t; }
    /** What of this screen may be stored, to know it again: its boxes, and what has no digits and nothing of theirs. It tells how many of the other texts could be this one. */
    private int said(Mark m, List<Piece> now, Set<Integer> hit, Set<Long> out) {
        Set<Integer> no = new HashSet<>(hit); if (m.plain()) for (Object[] x : runs(m, now)) no.addAll(ids(x)); int like = 0;
        for (Piece p : now) if (p.edit) out.add(hash("box " + p.key)); else if (!p.text.isEmpty()) { int[] l = m.of(p.text); if (!no.contains(p.of) && clean(m, l) && clean(m, letters(p.text))) out.add(hash("0" + p.text)); else if (!hit.contains(p.of) && fits(m.length, m.digits, m.bare, p.text)) like++; } return like;
    }
    /** Its hash says nothing about something that was copied. A number could be tried out, and in a long text it would take too long to find out. */
    private boolean clean(Mark m, int[] l) {
        if (l.length > 2000 || l.length >= 4 && m.starts.contains(hash(l))) return false; for (int c : l) if (Character.isDigit(c)) return false; for (int k = 0; k + SHORT <= l.length; k++) if (m.bits.contains(hash(l, k, SHORT))) return false;
        for (Map.Entry<Long, Integer> e : past.entrySet()) { int n = e.getValue(); for (int k = 0; k + n <= l.length && (n >= 4 || l.length == n); k++) if (hash(l, k, n) == e.getKey()) return false; } return true;
    }
    /** All that the next driver has to know: where something is, and of what it says only whether it has a digit. */
    JSONObject save() throws JSONException {
        news = false; JSONArray list = new JSONArray(); List<Watch> open = new ArrayList<>(late); if (watch != null && !watch.over) open.add(0, watch);
        for (Seen s : seen) {
            List<Long> k = new ArrayList<>(), o = new ArrayList<>(); for (Map.Entry<Long, Holds> e : s.keys.entrySet()) { Holds h = e.getValue(); k.add(e.getKey()); for (int n : h.spot) k.add((long) n); k.add((long) h.had); } for (int[] x : s.loose) for (int n : x) o.add((long) n);
            list.put(entry(s.id, s.app, s.at, s.length, s.bare, s.sure(), s.copy, s.said).put("keys", hex(k)).put("loose", hex(o)).put("asked", s.asked));
        }
        for (Watch w : open) { List<Long> b = new ArrayList<>(); for (Held h : w.boxes) { b.add(h.key); b.add((long) h.text.length); b.add(h.has ? 1L : 0L); } list.put(entry(w.id, w.app, w.at, w.mark.length, w.mark.bare, w.mark.digits, w.copy, w.said).put("late", new JSONObject().put("like", w.like).put("boxes", hex(b)))); }
        for (Left l : left) { List<Long> b = new ArrayList<>(); for (long[] h : l.boxes) { b.add(h[0]); b.add(h[1]); b.add(h[1] != MANY && h[2] == 1 ? 1L : 0L); } list.put(entry(l.id, l.app, l.at, l.length, l.bare, l.digits, l.copy, l.said).put("late", new JSONObject().put("like", l.like).put("boxes", hex(b))).put("asked", l.asked)); }
        return new JSONObject().put("list", list);
    }
    private static JSONObject entry(long id, long app, long at, int length, boolean bare, boolean digits, long copy, Set<Long> place) throws JSONException { return new JSONObject().put("id", hex(List.of(id))).put("app", hex(List.of(app))).put("at", at).put("long", length).put("bare", bare).put("digits", digits).put("copy", copy == 0 ? "" : hex(List.of(copy))).put("place", hex(place)); }
    private static List<Long> groups(String t, int n) throws JSONException { List<Long> l = numbers(t); if (l.size() % n != 0) throw new JSONException("not all numbers"); return l; }
    private static int[] spot(List<Long> l, int k) throws JSONException { int[] s = new int[3]; for (int j = 0; j < 3; j++) { long n = l.get(k + j); if (n < 0 || n > Integer.MAX_VALUE) throw new JSONException("no place"); s[j] = (int) n; } return s; }
    /** A guard with what the driver before this one knew. It throws when that cannot be read. */
    static Guard load(String key, JSONObject v) throws JSONException {
        Guard g = new Guard(); List<Long> k = numbers(key); if (k.size() != 2) throw new JSONException("no key"); g.key0 = k.get(0); g.key1 = k.get(1); g.news = true; if (v == null) return g;
        JSONArray l = v.getJSONArray("list"); for (int i = 0; i < l.length(); i++) {
            JSONObject e = l.getJSONObject(i); long id = one(e.getString("id")), app = one(e.getString("app")), at = e.getLong("at"); int length = e.getInt("long"); if (length <= 0) throw new JSONException("no length"); String c = e.getString("copy"); long copy = c.isEmpty() ? 0 : one(c); boolean bare = e.getBoolean("bare"), digits = e.getBoolean("digits"), gone = now() - at > KEPT; Set<Long> place = new TreeSet<>(numbers(e.getString("place")));
            if (!e.has("late")) {
                Seen s = new Seen(); s.id = id; s.asked = e.optBoolean("asked"); s.app = app; s.at = at; s.length = length; s.bare = bare; s.digits = digits; s.copy = copy; s.place = s.said = place; s.old = true; List<Long> b = groups(e.getString("keys"), 5), o = groups(e.getString("loose"), 3); for (int j = 0; j < o.size(); j += 3) s.loose.add(spot(o, j));
                for (int j = 0; j < b.size(); j += 5) { Holds h = new Holds(); h.spot = spot(b, j + 1); long n = b.get(j + 4); if (n < 0 || n > Integer.MAX_VALUE) throw new JSONException("no length"); h.had = (int) n; s.keys.put(b.get(j), h); } if (!gone) g.seen.add(s); continue;
            }
            JSONObject o = e.getJSONObject("late"); Left w = new Left(); w.id = id; w.asked = e.optBoolean("asked"); w.app = app; w.at = at; w.length = length; w.bare = bare; w.digits = digits; w.copy = copy; w.said = place; w.like = o.getInt("like"); List<Long> b = groups(o.getString("boxes"), 3); for (int j = 0; j < b.size(); j += 3) w.boxes.add(new long[]{b.get(j), b.get(j + 1), b.get(j + 2)}); if (!gone) g.left.add(w);
        }
        return g;
    }
    /** What the last look hid only by a guess and nobody was asked about yet: the elements, and which places those are. */
    Set<Integer> doubt = new TreeSet<>(); Set<Long> doubtful = new HashSet<>();
    private void guess(long id, boolean asked, Set<Integer> hit) { if (!asked && !hit.isEmpty()) { doubtful.add(id); doubt.addAll(hit); } }
    /** The texts that they let the agent see, for each such place. */
    private final Map<Long, Set<Long>> freed = new HashMap<>(); /** The goal is their own. Nobody else gets to see those texts. */ boolean own;
    /** They were asked about these places. After a yes exactly the texts that they saw are no longer hidden there. That is not stored, because one of them can be what they copied. After a no all stays as it is and nobody asks again. */
    void settle(Set<Long> ids, boolean yes, Set<Long> texts) {
        doubt = new TreeSet<>(); doubtful = new HashSet<>(); if (yes) { own = true; for (long i : ids) freed.computeIfAbsent(i, k -> new HashSet<>()).addAll(texts); return; }
        news = true; for (Seen s : seen) s.asked |= ids.contains(s.id); for (Left l : left) l.asked |= ids.contains(l.id);
    }
    /** What of this is still hidden when a guess is all there is: not an element of which they saw every text and said yes, and not such a box when it now holds just what the agent wrote itself. */
    private Set<Integer> still(long id, Set<Integer> hit, List<Piece> now) {
        Set<Long> f = freed.get(id); if (f == null || !this.own) return hit; Set<Integer> out = new HashSet<>(); for (Piece p : now) if (hit.contains(p.of) && !p.text.isEmpty()) {
            long box = hash("seen " + p.key), own = hash("own " + p.key + ' ' + p.text); if (f.contains(hash(p.text)) || p.edit && f.contains(own)) { if (p.edit) f.add(box); continue; }
            int[] l = letters(p.text); boolean mine = false; for (int[] w : wrote) mine |= l.length > 0 && Arrays.equals(l, w); if (p.edit && mine && f.contains(box)) f.add(own); else out.add(p.of);
        }
        return out;
    }
    /** The elements that hold it now. */
    Set<Integer> look(List<Piece> now, String app) {
        long front = here = hash(app); Watch w = watch;
        if (w != null) {
            Set<Integer> hit = come(w, now); boolean done = w.done();
            if (!hit.isEmpty()) { came = news = true; met.add(w.mark.whole); watch = null; late.removeIf(o -> o.mark.whole == w.mark.whole && (o.app == w.app || o.app == front)); seen.add(found(w, hit, now)); }
            else if (done && (w.app != here || unread)) { news = true; watch = null; later(w); } else { news |= done && !w.over; w.over |= done; }
        }
        List<Watch> open = late; late = new ArrayList<>(); for (Watch o : open) {
            boolean done = o.done(); if (o.app != here && done) { o.away = true; late.add(o); continue; }
            Set<Integer> hit = come(o, now); List<Long> boxes = new ArrayList<>(); for (Held h : o.boxes) boxes.add(h.key); if (!hit.isEmpty()) { news = true; seen.add(0, found(o, hit, now)); } else if (done && same(o.place, boxes, now)) news = true; else { o.away |= done; late.add(o); }
        }
        Set<Integer> out = new HashSet<>(), sure = new HashSet<>(); doubt = new TreeSet<>(); doubtful = new HashSet<>(); List<Left> before = left; left = new ArrayList<>(); for (Left l : before) {
            if (l.app != here) { left.add(l); continue; } Set<Integer> hit = after(l, now); Set<Integer> copy = copied(l.length, l.bare, l.said, List.of(), now); boolean page = same(l.said, l.keys(), now); Set<Integer> all = new HashSet<>(hit); all.addAll(copy); if (l.mark == null) { all = still(l.id, all, now); guess(l.id, l.asked, all); } out.addAll(all);
            if (page && !hit.isEmpty()) { news = true; seen.add(0, arrived(l, hit, now)); } else { boolean done = now() - l.at > LATE / 1000; if (done && hit.isEmpty() && copy.isEmpty() && (page || within(l, now))) news = true; else { l.away |= done; left.add(l); } }
        }
        // It is gone only when the box where it was no longer has it. Elsewhere it may just be out of sight.
        long t = now(); for (Iterator<Seen> i = seen.iterator(); i.hasNext(); ) {
            Seen s = i.next(); if (s.old && s.app != here) continue; if (s.mark == null) learn(s, now); Set<Integer> hit = s.mark == null ? unread(s, now) : there(s, now); if (s.mark != null && s.app == here && !hit.isEmpty()) news |= moved(s, hit, now); if (s.mark == null) { Set<Integer> l = still(s.id, hit, now); guess(s.id, s.asked, l); out.addAll(l); } else { sure.addAll(hit); out.addAll(hit); }
            if (!hit.isEmpty()) { if (t - s.at > 86_400 && sees(s, now)) { s.at = t; news = true; } } else if (s.app == here && !s.keys.isEmpty() && same(s.place, s.keys.keySet(), now)) { i.remove(); news = true; }
        }
        doubt.removeAll(sure); if (doubt.isEmpty()) doubtful.clear(); return out;
    }
    private Seen found(Watch w, Set<Integer> hit, List<Piece> now) {
        Seen s = new Seen(); s.id = w.id; s.mark = w.mark; s.length = w.mark.length; s.bare = w.mark.bare; s.copy = w.copy; s.app = here; s.at = now();
        for (Piece p : now) if (p.edit && hit.contains(p.of)) { long k = hash(p.key); int[] old = {}; for (Held h : w.boxes) if (h.key == k) { old = h.text; break; } Holds h = new Holds(); h.was = hash(old); h.known = true; h.had = old.length; h.spot = spot(w.mark, old, w.mark.of(p.text)); s.keys.put(k, h); } moved(s, hit, now); return s;
    }
    /** Notes where it is now. True when that is somewhere else than before. */
    private boolean moved(Seen s, Set<Integer> hit, List<Piece> now) {
        Mark m = s.mark; boolean more = false; List<int[]> loose = new ArrayList<>(); for (Piece p : now) if (hit.contains(p.of) && !p.text.isEmpty()) {
            int[] l = m.of(p.text); if (!p.edit) { boolean in = false; if (m.plain()) { in = line(m, p); for (int k = 0; !in && k + m.run <= l.length; k++) in = m.runs.contains(hash(l, k, m.run)); } if (in) loose.add(spot(m, null, l)); continue; }
            long k = hash(p.key), with = hash(l); Holds h = s.keys.get(k); if (h != null && h.with == with) continue; h = h == null ? new Holds() : h.copy(); int[] at = h.spot; if (h.with != 0 || at[1] == 0 || at[0] + at[1] + at[2] != l.length) h.spot = spot(m, null, l); h.with = with; s.keys.put(k, h); more = true;
        }
        // A box can be on every page. Then the page stays the one where it came up.
        if (m.brief() && s.place != null && !on(s.place, s.title, now) && !on(s.last, s.title, now)) return more;
        s.last = place(now, hit); if (loose.isEmpty() && s.keys.isEmpty()) loose.add(new int[3]); Set<Long> there = new HashSet<>(); for (Piece p : now) if (p.edit) there.add(hash(p.key)); if (!there.containsAll(s.keys.keySet())) return more;
        Set<Long> said = new TreeSet<>(); said(m, now, hit, said); more |= !said.equals(s.said) || !Arrays.deepEquals(loose.toArray(), s.loose.toArray()); s.loose = loose; s.said = said; s.place = s.last; s.title = title(now, hit); return more;
    }
    /** Where all of it is in these letters, or else as much of it as there is. */
    private int[] spot(Mark m, int[] old, int[] l) {
        if (m.length <= 300) for (int k = 0; k + m.length <= l.length; k++) if (hash(l, k, m.length) == m.whole) return new int[]{k, m.length, l.length - k - m.length};
        if (old != null) { int[] d = differ(old, l); if (d[0] < d[1]) return new int[]{d[0], d[1] - d[0], l.length - d[1]}; } int first = -1, last = 0; for (int k = 0; m.run > 0 && k + m.run <= l.length; k++) if (m.runs.contains(hash(l, k, m.run))) { if (first < 0) first = k; last = k + m.run; }
        if (first < 0) return new int[]{0, l.length, 0}; if (first + m.length <= l.length && hash(l, first, m.length) == m.whole) last = first + m.length; return new int[]{first, last - first, l.length - last};
    }
    /** On the page as it was then: what stands where it was may be it. That can be wrong, so it hides more and never less. */
    private void learn(Seen s, List<Piece> now) {
        Set<Long> page = place(now, Collections.emptySet()); for (Piece p : now) if (p.edit && size(p.text, s.bare) == 0 && s.keys.containsKey(hash(p.key))) s.blank.put(hash(p.key), page);
        if (s.place.isEmpty() || !page.containsAll(s.place)) return; List<Object[]> l = new ArrayList<>();
        for (Piece p : now) if (p.edit) { long k = hash(p.key); boolean had = false; for (Object[] g : s.guess) had |= (Long) g[0] == k; Holds h = s.keys.get(k); if (!had && h != null && whole(p, s, h.spot)) l.add(new Object[]{k, part(p.text, s.bare, h.spot), hash(of(p.text, s.bare))}); }
        for (Piece p : now) if (fresh(s.place, p)) for (int[] o : s.loose) if (whole(p, s, o)) { l.add(new Object[]{0L, part(p.text, s.bare, o), 0L}); break; }
        for (Object[] g : l) { Mark m = mark((String) g[1]); boolean had = m == null || s.guess.size() >= 20; if (!had) for (Object[] o : s.guess) had |= o[0].equals(g[0]) && ((Mark) o[1]).whole == m.whole; if (!had) s.guess.add(new Object[]{g[0], m, g[2]}); }
    }
    private Mark mark(String t) { Mark m = new Mark(t); return m.length == 0 ? null : m; }
    /** As long as then, and all of it was there. */
    private static boolean whole(Piece p, Seen s, int[] o) { return o[1] == s.length && size(p.text, s.bare) == o[0] + o[1] + o[2] && (!s.digits || digits(p.text)); }
    /** It is still there, and that is not only guessed from its length. */
    private boolean sees(Seen s, List<Piece> now) {
        if (s.mark != null) return true; if (!same(s.place, s.keys.keySet(), now)) return false;
        for (Piece p : now) { Holds h = p.edit ? s.keys.get(hash(p.key)) : null; if (h != null && h.spot[1] > 0 && h.spot[0] + h.spot[1] + h.spot[2] == size(p.text, s.bare)) return true; } return false;
    }
    /** A text outside of the boxes that this page did not have. */
    private boolean fresh(Set<Long> place, Piece p) { return !p.edit && !p.text.isEmpty() && !place.contains(hash("0" + p.text)); }
    /** Where a text is that may be it: it was in the clipboard since the restart and is as long, or it stands where it was. Wrong is no harm. */
    private Set<Integer> copied(int length, boolean bare, Set<Long> place, List<Object[]> guess, List<Piece> now) {
        Set<Integer> out = new HashSet<>(); List<Mark> l = new ArrayList<>(); for (Mark m : alike.values()) if (m.length == length && m.bare == bare) l.add(m); for (Object[] g : guess) l.add((Mark) g[1]);
        for (Mark m : l) if ((lent == null || lent != m.whole) && m.plain() && (!m.brief() || place.isEmpty() || close(length, place, now))) { for (Object[] r : runs(m, now)) out.addAll(ids(r)); for (Piece p : now) if (line(m, p)) out.add(p.of); } return out;
    }
    /** They said yes to a text, and what else is there is too short to be the other one. */
    private boolean allowed(int length, boolean bare, Piece p) { if (yes == null || yes.bare != bare) return false; int[] l = yes.of(p.text); return l.length < yes.length + length && has(yes, l); }
    /** Whether this box may still hold it. Not when it holds as much as before and that cannot be it, nor what was typed on a page where it was empty, nor when it was seen to change into something without it. */
    private boolean holds(Seen s, Holds h, Piece p, Set<Long> page) {
        long k = hash(p.key); int[] l = of(p.text, s.bare); int n = l.length; boolean could = !s.digits || digits(p.text); if (n == 0 || n == h.had && (n < s.length || !could)) return false;
        Set<Long> b = s.blank.get(k); if (b != null) { int m = 0; for (long x : b) if (page.contains(x)) m++; boolean there = m * 10 >= b.size() * 9; for (long x : s.place) there &= !page.contains(x) || b.contains(x); if (there) return false; }
        for (Object[] g : s.guess) if ((Long) g[0] == k) return hash(l) == (Long) g[2] || has((Mark) g[1], l) || s.digits && could && n >= s.length; return true;
    }
    /** What is hidden while nobody knows what it says: each box where it was, or that has another name now. If it was outside of boxes too: what could be it by its length and by whether it has a digit, on a page that is half the same also with other words around it. */
    private Set<Integer> unread(Seen s, List<Piece> now) {
        Set<Long> page = place(now, Collections.emptySet()), there = new HashSet<>(); for (Piece p : now) if (p.edit) there.add(hash(p.key)); boolean near = close(s.length, s.place, now), renamed = near && !there.containsAll(s.keys.keySet()); Set<Integer> out = new HashSet<>();
        for (Piece p : now) if (p.edit) { Holds h = s.keys.get(hash(p.key)); if (h != null ? holds(s, h, p, page) : renamed && !s.place.contains(hash("box " + p.key)) && size(p.text, s.bare) >= s.length && (!s.digits || digits(p.text))) out.add(p.of); }
        boolean wide = s.length >= BRIEF || s.place.isEmpty(), same = !s.loose.isEmpty() && !s.digits && same(s.place, s.keys.keySet(), now); int few = Integer.MAX_VALUE; for (int[] o : s.loose) few = Math.min(few, o[1] > 0 ? o[1] : Math.min(SHORT, s.length));
        if (!s.loose.isEmpty()) for (Piece p : now) if (fresh(s.place, p)) {
            int n = size(p.text, s.bare); if (s.digits) { if (fits(s.length, true, s.bare, p.text) && (near || wide && n == s.length)) out.add(p.of); continue; }
            // It may be cut or in lines, and no digit tells it from other words.
            boolean like = n == s.length; for (int[] o : s.loose) like |= o[0] + o[1] + o[2] == n; if (same || near && n >= few || wide && n > 0 && like) out.add(p.of);
        }
        for (Piece p : now) if (out.contains(p.of) && allowed(s.length, s.bare, p)) out.remove(p.of); out.addAll(copied(s.length, s.bare, s.place, s.guess, now)); return out;
    }
    /** What may have come up after the end of the driver before this one: a box that changed since, a new one with as many letters, or such a text elsewhere on that page. */
    private Set<Integer> after(Left l, List<Piece> now) {
        boolean some = l.length >= SHORT || l.digits && l.length >= 4; Set<Integer> out = new HashSet<>(), like = new HashSet<>(), mine = new HashSet<>(); Map<Long, Integer> nth = new HashMap<>(); int n = 0; // mine: boxes that held it before
        for (Piece p : now) if (p.edit) {
            long key = hash(p.key); int k = nth.merge(key, 1, Integer::sum); long[] b = null; for (long[] x : l.boxes) if (x[0] == key && --k == 0) { b = x; break; } int[] c = of(p.text, l.bare); boolean could = c.length == l.length && (!l.digits || digits(p.text));
            if (b != null && b[1] == c.length && b[2] == 1) { mine.add(p.of); continue; } if (c.length > 0 && (b == null ? could : b[1] == MANY ? b[2] != hash(c) : b[1] != c.length || some && could)) out.add(p.of);
        }
        if (some && near(l.said, now, 2)) for (Piece p : now) if (fresh(l.said, p) && fits(l.length, l.digits, l.bare, p.text)) { like.add(p.of); n++; } if (n > l.like) out.addAll(like);
        if (l.mark != null) { Set<Integer> is = new HashSet<>(); List<Piece> rest = new ArrayList<>(); for (Piece p : now) { if (!mine.contains(p.of)) rest.add(p); if (p.edit && has(l.mark, l.mark.of(p.text))) is.add(p.of); } for (Object[] r : runs(l.mark, rest)) is.addAll(ids(r)); out.retainAll(is); }
        for (Piece p : now) if (out.contains(p.of) && allowed(l.length, l.bare, p)) out.remove(p.of); return out;
    }
    /** At least half of that page. A short text is on other pages too, and a browser has the same buttons on all of them, so with another title it takes three quarters. */
    private boolean close(int length, Set<Long> place, List<Piece> now) {
        if (!near(place, now, 2)) return false; boolean other = false; if (length < BRIEF) for (Piece p : now) other |= p.key.equals(TITLE) && fresh(place, p); if (!other) return true;
        Set<Long> page = place(now, Collections.emptySet()); int n = 0; for (long h : place) if (page.contains(h)) n++; return n * 4 >= place.size() * 3;
    }
    /** The words of its title, without numbers that count something. 0 when it has none or has their text in it. */
    private long title(List<Piece> l, Set<Integer> hit) { for (Piece p : l) if (!p.edit && p.key.equals(TITLE)) return hit.contains(p.of) ? 0 : hash(Arrays.stream(letters(p.text)).filter(c -> !Character.isDigit(c)).toArray()); return 0; }
    /** This page, also scrolled, and not another one of the same app. */
    private boolean on(Set<Long> place, long title, List<Piece> now) { long t = title(now, Set.of()); return title == 0 || t == 0 ? near(place, now, 2) : t == title && near(place, now, 4); }
    /** At least half of what that page said, or a third and so on. */
    private boolean near(Set<Long> place, List<Piece> now, int part) { Set<Long> page = place(now, Collections.emptySet()); int n = 0; for (long h : place) if (page.contains(h)) n++; return !place.isEmpty() && n * part >= place.size(); }
    /** A part of that page, such as beside a keyboard: it says nothing new, and a box of it can be seen. */
    private boolean within(Left l, List<Piece> now) {
        int all = 0, known = 0; boolean box = false; for (Piece p : now) if (p.edit) box |= l.keys().contains(hash(p.key)); else if (!p.text.isEmpty() && p.text.codePoints().noneMatch(Character::isDigit)) { all++; if (!fresh(l.said, p)) known++; } return box && all > 0 && known * 10 >= all * 9;
    }
    private Seen arrived(Left l, Set<Integer> hit, List<Piece> now) {
        Seen s = new Seen(); s.asked = l.asked; s.id = l.id; s.mark = l.mark; s.length = l.length; s.bare = l.bare; s.digits = l.digits; s.copy = l.copy; s.app = l.app; s.place = s.said = l.said; s.at = now(); s.old = true; int[] all = {0, l.length, 0};
        for (Piece p : now) if (hit.contains(p.of)) {
            if (!p.edit) { if (!p.text.isEmpty()) s.loose.add(size(p.text, l.bare) == l.length ? all : new int[3]); continue; } Holds h = new Holds(); long k = hash(p.key); int n = size(p.text, l.bare); boolean empty = true; for (long[] b : l.boxes) if (b[0] == k) { empty = b[1] == 0; break; } if (empty && n == l.length) h.spot = all;
            else if (theirs != null && theirs.length == l.length) { int[] o = spot(theirs, null, theirs.of(p.text)); if (o[1] == l.length && o[1] < n) h.spot = o; } s.keys.put(k, h);
        }
        return s;
    }
    @SuppressWarnings("unchecked") private static Set<Integer> ids(Object[] run) { return (Set<Integer>) run[1]; }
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
            int[] d = w; if (old != null) { int[] e = differ(old.text, w); d = Arrays.copyOfRange(w, e[0], e[1]); }
            // What it took the place of can begin or end with the same letters.
            if (d.length > 0 && !m.plain() && old != null) { int[] e = differ(old.text, w); for (int s = Math.max(0, e[1] - m.length); s <= e[0] && s + m.length <= w.length; s++) if (hash(w, s, m.length) == m.whole) { d = Arrays.copyOfRange(w, s, s + m.length); break; } }
            for (int[] x : new int[][]{d, w}) if (x.length == m.length && hash(x) == m.whole || m.length >= SHORT && !m.common && m.starts.contains(hash(x))) out.add(p.of);
            int n = all.length; all = Arrays.copyOf(all, n + d.length); System.arraycopy(d, 0, all, n, d.length); boxes.add(p.of);
        }
        if (all.length == m.length && hash(all) == m.whole) out.addAll(boxes);
        if (m.brief() && met.contains(m.whole) && !(on(was.place, was.title, now) && near(was.place, now, 2))) { boolean box = false; for (Piece p : now) box |= p.edit && out.contains(p.of); if (!box) out.clear(); }
        boolean line = !out.isEmpty(); for (Piece p : fresh) if (!line && m.of(p.text).length >= LINE && line(m, p)) line = !was.lines.contains(hash(m.of(p.text)));
        if (line) for (Piece p : fresh) if (line(m, p)) out.add(p.of); return out;
    }
    /** A line of it. Fewer letters could be anything. */
    private boolean line(Mark m, Piece p) { int[] l = m.of(p.text); if (l.length < 2 * SHORT) return false; for (int k = 0; k + SHORT <= l.length; k++) if (!m.bits.contains(hash(l, k, SHORT))) return false; return true; }
    /** Where it still is. */
    @SuppressWarnings("unchecked") private Set<Integer> there(Seen s, List<Piece> now) {
        Mark m = s.mark; Set<Integer> out = new HashSet<>(); if (m.plain()) for (Object[] r : runs(m, now)) out.addAll((Set<Integer>) r[1]);
        for (Piece p : now) { Holds old = p.edit ? s.keys.get(hash(p.key)) : null; int[] l = m.of(p.text); long h = hash(l); if (m.plain() ? line(m, p) || old != null && m.starts.contains(h) : old != null && !p.text.isEmpty() && !(old.known && h == old.was) && (h == old.with || has(m, l))) out.add(p.of); }
        if (m.brief() && !out.isEmpty() && !on(s.place, s.title, now) && !on(s.last, s.title, now)) { Set<Integer> own = new HashSet<>(); for (Piece p : now) if (p.edit && s.keys.containsKey(hash(p.key))) own.add(p.of); out.retainAll(own); } return out;
    }
    private boolean has(Mark m, int[] l) { for (int k = 0; k + m.length <= l.length; k++) if (hash(l, k, m.length) == m.whole) return true; return false;
    }
}
