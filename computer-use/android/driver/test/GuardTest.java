package plan6;

import java.util.*;
import org.json.*;

/** Runs on the computer, without a phone: bash android/driver/test/guard.sh */
public final class GuardTest {
    static final String KEY = "00112233445566778899aabbccddeeff"; static final JSONObject[] had = {null};
    /** A text that begins with > is in a text box. */
    static List<Guard.Piece> screen(String... l) { List<Guard.Piece> out = new ArrayList<>(); for (int k = 0; k < l.length; k++) { boolean e = l[k].startsWith(">"); out.add(new Guard.Piece(k, e ? l[k].substring(1) : l[k], e, e ? "box" : "")); } return out; }
    static void is(Object a, Object b, String why) { if (!Objects.equals(a, b)) throw new AssertionError(why + ": " + a + ", not " + b); }
    static final Set<Integer> NONE = Set.of(), BOX = Set.of(1);
    static Guard first(String copied) throws JSONException { Guard g = Guard.load(KEY, null); g.theirs(1, copied); return g; }
    /** The driver ends, and another one gets what plan6 stored. */
    static Guard restart(Guard g) throws JSONException {
        JSONObject v = new JSONObject(g.save().toString()), all = had[0] == null ? new JSONObject() : had[0].getJSONObject("new"); for (Iterator<String> i = v.getJSONObject("new").keys(); i.hasNext(); ) { String k = i.next(); all.put(k, v.getJSONObject("new").get(k)); } is(g.news, false, "all is said");
        had[0] = new JSONObject().put("list", v.get("list")).put("new", all); return Guard.load(KEY, new JSONObject(had[0].toString()));
    }
    static boolean refused(String key, JSONObject v) { try { Guard.load(key, v); return false; } catch (JSONException e) { return true; } }
    static List<int[]> put(String... c) throws Exception { Guard g = first(c[0]); g.before(screen(">" + c[1]), "a"); g.look(screen(">" + c[2]), "a"); return g.put(List.of(c[1]), List.of(c[2])); }
    public static void main(String[] a) throws Exception {
        is(first(null).letterHash("PIN 4711"), 7639196524035683448L, "the same as guard.rs");
        for (String t : new String[]{"hunter2secret", "4711", "ok", "👍", "Jakarta", "Dear Ana, the code for the door is 4711 and the key lies under the blue pot."}) {
            String[] was = {"Note", ">hi ", "x"}, bad = {"Note", ">hi " + t, "x"}; had[0] = null; Guard g = first(t); g.before(screen(was), "a"); is(g.look(screen(bad), "a"), BOX, t); is(g.came, true, t); g.over();
            for (int n = 0; n < 3; n++) { g = restart(g); g.theirs(2, n > 0 ? "something else" : null); is(g.look(screen(bad), "a"), BOX, t + " after a restart"); is(g.came, false, t); }
            is(g.look(screen("Note", ">hi " + t + " and more", "x"), "a"), BOX, t + ": more was added"); is(g.look(screen(bad), "b"), NONE, t + ": what another app says is theirs"); is(g.look(screen("List", "x"), "a"), NONE, t); is(g.look(screen(bad), "a"), BOX, t + ": another page of the app was shown");
            is(g.look(screen("Note", ">own words", "x"), "a"), NONE, t + ": what the person wrote"); g = restart(g); is(had[0].getJSONArray("list").length(), 0, t + ": it was gone"); is(g.look(screen(bad), "a"), NONE, t + ": so this is somebody else's doing");
            // It comes only after the end.
            had[0] = null; g = first(t); g.before(screen(was), "a"); is(g.look(screen(was), "a"), NONE, t); g = restart(g); g.theirs(2, "something else"); is(g.look(screen("Home"), "b"), NONE, t); is(g.look(screen(bad), "a"), BOX, t + ": late"); is(g.came, false, t); is(restart(g).look(screen(bad), "a"), BOX, t + ": and after one more");
            g = first(t); g.before(screen(was), "a"); g.look(screen(was), "a"); g.over(); is(g.look(screen(bad), "a"), BOX, t + ": the next goal, same driver"); is(g.came, false, t);
        }
        Guard g = first("hunter2secret"); g.before(screen("hunter2secret", ">hunter2secret"), "a"); is(restart(g).look(screen("hunter2secret", ">hunter2secret"), "a"), NONE, "it was there before the step");
        g = first("hunter2secret"); g.before(screen("Note", ">"), "a"); g.look(screen("Note", ">"), "a"); is(g.open() && g.due() > 5000, true, "somebody has to look"); g.free(); is(g.open() || g.due() >= 0, false, "a person"); is(g.look(screen("Note", ">hunter2secret"), "a"), NONE, "a person put it in");
        g = first("hunter2secret"); g.before(screen("My note", ">Dear Ana"), "my.app"); g.look(screen("My note", ">Dear Ana hunter2secret"), "my.app"); g.before(screen("My note", ">Dear Ana"), "my.app"); JSONObject v = g.save(); String s = v.toString().toLowerCase(); for (String w : new String[]{"hunter", "secret", "dear", "ana", "my", "note"}) is(s.contains(w), false, w + " can be read");
        is(v.getJSONArray("list").length(), 2, "found, and the last step"); is(refused(KEY, v), false, "good marks"); for (String k : new String[]{"", "xyz", "0011", KEY.replace('f', 'g')}) is(refused(k, v), true, "the key " + k);
        for (Object[] c : new Object[][]{{"list", 1}, {"new", JSONObject.NULL}, {"new", new JSONObject()}}) is(refused(KEY, new JSONObject(v.toString()).put((String) c[0], c[1])), true, "bad " + c[0]);
        for (Object[] c : new Object[][]{{0, "keys", "0011"}, {0, "app", "z"}, {0, "at", "now"}, {1, "boxes", "0011223344556677"}, {1, "says", "?"}, {1, "had", "x"}}) { JSONObject b = new JSONObject(v.toString()), e = b.getJSONArray("list").getJSONObject((int) c[0]); if ((int) c[0] == 1) e = e.getJSONObject("late"); e.put((String) c[1], c[2]); is(refused(KEY, b), true, "bad " + c[1]); }
        // What was marked has letters in common with it, or the app wrote it another way, or a limit cut something off.
        for (String[] c : new String[][]{{"PIN 4711", "Dear Paul", "Dear PIN 4711", "the same letter in front"}, {"4711 for Ana", "Dear Bea", "Dear 4711 for Ana", "behind"}, {"PIN 4711 is it, Pal", "Dear Paul", "Dear PIN 4711 is it, Pal", "on both sides"}, {"PIN 4711", "PIN 4712", "PIN 4711", "all but one"}, {"PIN 4711", "PIN 4711 and more", "PIN 4711", "it was there already, in a longer text"}, {"it's \"4711\" - ok...", "Dear Ana ", "Dear Ana it’s “4711” — ok…", "curly quotes"}, {"1234567", "", "1,234,567", "commas"}, {"34567", "12", "1,234,567", "commas over all of it"}, {"1234567", "19", "1.234.567", "dots, over the same digit"}, {"the PIN is 4711", "Dear tom", "Dear the PIN i", "cut by a limit, over the same letter"}, {"PIN 4711", "Dear Ana, thanks", "Dear PIN 4711Ana, th", "their end is cut off"}, {"👍 4711", "Dear Ana", "👍 4711 Dear Ana", ""}}) is(put(c) != null, true, c[3] + ": " + c[2]);
        for (String[] c : new String[][]{{"PIN 4711", "Dear Paul", "Dear PIN 4711 and more"}, {"PIN 4711", "Dear Paul", "Dear Bob PIN 4711"}, {"PIN 4711", "Dear Paul", "Dear PIN 4711👍"}, {"1234567", "1", "1,234,5678"}, {"PIN 4711", "Dear Paul, thanks", "Dear PIN 4711, hugs"}}) is(put(c) != null, false, c[2]);
        String big = "4711 abc ".repeat(9000); is(put(big, "", big.substring(0, 50_000)) != null, true, "a part of a long one"); long t = System.nanoTime(); put("a".repeat(9000), "a".repeat(20_000), "a".repeat(9000) + "b" + "a".repeat(9000)); is(System.nanoTime() - t < 2_000_000_000L, true, "quick");
        g = first("Peter"); g.before(screen(">Dear Paul"), "a"); is(g.look(screen(">Dear Peter"), "a"), Set.of(0), "a word over another that begins the same"); g = first("Peter"); g.before(screen(">Dear Peter x"), "a"); is(g.look(screen(">Dear Peter"), "a"), NONE, "it was there");
        // Time goes by.
        g = first("hunter2secret"); g.before(screen("Note", ">"), "a"); Guard h = first("hunter2secret"); h.before(screen("Note", ">"), "a"); h.before(screen("Map"), "b"); Guard i = restart(g); Thread.sleep(Guard.LATE + 200); is(g.due(), 0L, "now"); g.look(screen("Note", ">"), "a"); is(g.due(), -1L, "looked"); is(g.save().getJSONArray("list").length(), 0, "nothing came, so there is nothing to remember");
        h.look(screen("Map"), "b"); is(h.due(), -1L, "nothing to look for now"); is(h.look(screen("Note", ">hunter2secret"), "a"), BOX, "in the app that was left"); is(i.look(screen("Note", ">"), "a"), NONE, "after a restart"); is(i.look(screen("Note", ">hunter2secret"), "a"), NONE, "it did not come, so this is theirs");
        System.out.println("ALL PASS");
    }
}
