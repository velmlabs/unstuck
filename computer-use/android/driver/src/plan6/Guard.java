package plan6;

import java.util.*;

/** Notices when a step of the agent put on the screen what the person had copied. Of their text only salted hashes are kept, and only in memory. The same as guard.rs of the desktop driver. */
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

    /** What was copied: the hash of all, and of each run of letters. */
    private final class Mark {
        final int length, run; final long whole; final Set<Long> runs = new HashSet<>(), starts = new HashSet<>(), bits = new HashSet<>(); final boolean digits, bare, /** A word such as "Jakarta", which many screens say by themselves. */ common;
        Mark(String t) {
            int[] l = letters(t); bare = l.length == 0; if (bare) l = signs(t); length = l.length; run = length < SHORT ? length : Math.max(SHORT, Math.min(RUN, length * 6 / 10)); whole = hash(l, 0, length);
            for (int k = 0; run > 0 && k + run <= length; k++) runs.add(hash(l, k, run)); for (int n = 4; n <= Math.min(RUN, length); n++) starts.add(hash(l, 0, n)); for (int k = 0; k + SHORT <= length; k++) bits.add(hash(l, k, SHORT));
            boolean d = false; for (int c : l) d |= Character.isDigit(c); digits = d; common = common(t);
        }
        int[] of(String t) { return bare ? signs(t) : letters(t); }
        /** It counts wherever it comes up, not only in a text box that took exactly it. */
        boolean plain() { return !common && (length >= SHORT || length >= 4 && digits); }
    }
    /** One or two short words, written as words are. Codes and passwords mostly have digits, signs or capitals in the middle. */
    private static boolean common(String t) { return letters(t).length < LINE && t.trim().replaceAll("['’]", "").matches("[\\p{Lu}\\p{Ll}]\\p{Ll}*(?:[ -][\\p{Lu}\\p{Ll}]\\p{Ll}*)?"); }
    /** Something of theirs that a step brought up and that may still be there: with the text boxes, and the hash of what they held before. */
    private static final class Seen { Mark mark; final Map<String, Long> keys = new HashMap<>(); String app; }

    private final long salt, times; private long number = Long.MIN_VALUE; private Mark theirs, mark; private List<Piece> was; private long since; private Long lent;
    private final Set<Long> past = new HashSet<>(); private final ArrayDeque<int[]> wrote = new ArrayDeque<>(); private final List<Seen> seen = new ArrayList<>();
    /** A step brought it up, and nobody has dealt with that yet. */
    boolean came;
    Guard() { java.security.SecureRandom r = new java.security.SecureRandom(); salt = r.nextLong(); times = r.nextLong() | 1; }

    private long hash(int[] l, int from, int n) { long h = salt ^ n; for (int k = from; k < from + n; k++) { h = (h ^ l[k]) * times; h ^= h >>> 29; } return h; }
    private long hash(int[] l) { return hash(l, 0, l.length); }
    /** Only letters and digits, so that another way of writing it makes no difference. */
    static int[] letters(String t) { return t.codePoints().filter(Character::isLetterOrDigit).map(Character::toLowerCase).toArray(); }
    /** For what has no letters, such as an emoji. */
    static int[] signs(String t) { return t.codePoints().filter(c -> !Character.isWhitespace(c)).toArray(); }

    /** Whether what they copied has to be read again. */
    boolean unknown(long n) { return n < 0 || n != number; }
    /** What is in the clipboard and not from the agent. null: nothing, or it cannot be read, which then nobody can paste either. */
    void theirs(long n, String t) { number = n; theirs = t == null ? null : new Mark(t); if (theirs != null && theirs.length == 0) theirs = null; if (theirs != null) past.add(theirs.whole); }
    /** The same text as something of theirs since this began. */
    boolean wasTheirs(String t) { int[] l = letters(t); return past.contains(hash(l.length == 0 ? signs(t) : l)); }
    /** The agent knows this text already. */
    void wrote(String t) { if (wrote.size() == 50) wrote.removeFirst(); wrote.add(letters(t)); }
    /** They allowed what they copied last to be used. */
    void lend() { lent = theirs == null ? null : theirs.whole; free(); came = false; if (lent != null) seen.removeIf(s -> s.mark.whole == lent); }
    /** A new goal or a person at the device. What was already found stays hidden. */
    void over() { free(); came = false; lent = null; wrote.clear(); }
    /** The step was taken back, and all that still holds it did so before. That was no secret then. */
    void undone() { if (!seen.isEmpty()) seen.remove(seen.size() - 1); }
    void free() { was = null; mark = null; }
    boolean watching() { return was != null; }
    /** Before a step: from now on it must not come up. */
    void before(List<Piece> now) {
        free(); if (theirs == null || lent != null && lent == theirs.whole) return; int n = theirs.length;
        for (int[] w : wrote) for (int k = 0; k + n <= w.length; k++) if (hash(w, k, n) == theirs.whole) return; was = now; mark = theirs; since = android.os.SystemClock.uptimeMillis();
    }
    /** Before a step that brings up nothing itself. What the one before did can still come. */
    void other() { if (was != null && android.os.SystemClock.uptimeMillis() - since > LATE) free(); }
    /** The driver before this one ended, and its last steps are not known. What is there now is hidden, and what comes later is found. */
    void again(List<Piece> now, String app) {
        before(new ArrayList<>()); if (was == null) return; Set<Integer> hit = come(mark, was, now); was = now;
        if (!hit.isEmpty()) { Seen s = new Seen(); s.mark = mark; s.app = app; for (Piece p : now) if (p.edit && hit.contains(p.of)) s.keys.put(p.key, hash(mark.of(""))); seen.add(s); }
    }
    /** The elements that hold it now. */
    Set<Integer> look(List<Piece> now, String app) {
        if (was != null) { Set<Integer> hit = come(mark, was, now); if (!hit.isEmpty()) {
            Seen s = new Seen(); s.mark = mark; s.app = app; for (Piece p : now) if (p.edit && hit.contains(p.of)) { String old = ""; for (Piece o : was) if (o.edit && o.key.equals(p.key)) { old = o.text; break; } s.keys.put(p.key, hash(mark.of(old))); }
            seen.add(s); came = true; free(); } }
        Set<Integer> out = new HashSet<>(); for (Iterator<Seen> i = seen.iterator(); i.hasNext(); ) { Seen s = i.next(); Set<Integer> hit = there(s, now); if (hit.isEmpty() && s.app.equals(app)) i.remove(); out.addAll(hit); } return out;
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
    private Map<Object, Integer> count(Mark m, List<Piece> l) { Map<Object, Integer> n = new HashMap<>(); for (Object[] r : runs(m, l)) n.merge(r[0], 1, Integer::sum); return n; }
    /** A short word that could be seen before the step is no secret: the agent may have put it in itself, by a suggestion. */
    private boolean says(Mark m, Piece p) {
        int[] last = {}; for (String w : p.text.split("[^\\p{L}\\p{N}'’]+")) { int[] l = letters(w); if (l.length == 0) continue; int[] both = Arrays.copyOf(last, last.length + l.length); System.arraycopy(l, 0, both, last.length, l.length); if (hash(l) == m.whole || hash(both) == m.whole) return true; last = l; } return false;
    }
    @SuppressWarnings("unchecked") private Set<Integer> come(Mark m, List<Piece> was, List<Piece> now) {
        if (!m.plain() && !m.digits && !m.bare) for (Piece p : was) if (says(m, p)) return new HashSet<>();
        Map<String, Integer> had = new HashMap<>(); for (Piece p : was) had.merge(p.edit + p.text, 1, Integer::sum); List<Piece> fresh = new ArrayList<>(); for (Piece p : now) if (!p.text.isEmpty() && had.merge(p.edit + p.text, -1, Integer::sum) < 0) fresh.add(p);
        Set<Integer> out = new HashSet<>();
        if (m.plain()) { List<Object[]> hits = runs(m, fresh); if (!hits.isEmpty()) { Map<Object, Integer> a = count(m, was), b = count(m, now); for (Object[] h : hits) if (Math.max(1, b.getOrDefault(h[0], 0)) > a.getOrDefault(h[0], 0)) out.addAll((Set<Integer>) h[1]); } }
        // Exactly it, put into a text box, or spread over several.
        Map<String, Integer> nth = new HashMap<>(); List<Integer> boxes = new ArrayList<>(); int[] all = {};
        for (Piece p : now) if (p.edit) {
            int k = nth.merge(p.key, 1, Integer::sum); int[] old = {}; for (Piece o : was) if (o.edit && o.key.equals(p.key) && --k == 0) { old = m.of(o.text); break; } int[] w = m.of(p.text); if (Arrays.equals(w, old) || w.length == 0) continue;
            int[] d = put(old, w); for (int[] x : new int[][]{d, w}) if (x.length == m.length && hash(x) == m.whole || m.length >= SHORT && !m.common && m.starts.contains(hash(x))) out.add(p.of);
            int n = all.length; all = Arrays.copyOf(all, n + d.length); System.arraycopy(d, 0, all, n, d.length); boxes.add(p.of);
        }
        if (all.length == m.length && hash(all) == m.whole) out.addAll(boxes);
        boolean line = !out.isEmpty(); for (Piece p : fresh) if (!line && m.of(p.text).length >= LINE && line(m, p)) { boolean old = false; for (Piece o : was) old |= Arrays.equals(m.of(o.text), m.of(p.text)); line = !old; }
        if (line) for (Piece p : fresh) if (line(m, p)) out.add(p.of); return out;
    }
    /** What was put into `old`. */
    private static int[] put(int[] old, int[] now) {
        int a = 0, b = 0, most = Math.min(old.length, now.length); while (a < most && old[a] == now[a]) a++; while (b < most - a && old[old.length - 1 - b] == now[now.length - 1 - b]) b++; return Arrays.copyOfRange(now, a, now.length - b);
    }
    /** A line of it. Fewer letters could be anything. */
    private boolean line(Mark m, Piece p) { int[] l = m.of(p.text); if (l.length < 2 * SHORT) return false; for (int k = 0; k + SHORT <= l.length; k++) if (!m.bits.contains(hash(l, k, SHORT))) return false; return true; }
    /** Where it still is. */
    @SuppressWarnings("unchecked") private Set<Integer> there(Seen s, List<Piece> now) {
        Mark m = s.mark; Set<Integer> out = new HashSet<>(); if (m.plain()) for (Object[] r : runs(m, now)) out.addAll((Set<Integer>) r[1]);
        for (Piece p : now) { Long old = p.edit ? s.keys.get(p.key) : null; if (m.plain() ? line(m, p) || old != null && m.starts.contains(hash(m.of(p.text))) : old != null && old != hash(m.of(p.text)) && !p.text.isEmpty()) out.add(p.of); } return out;
    }
}
