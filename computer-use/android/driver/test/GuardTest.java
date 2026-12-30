package plan6;

import java.util.*;
import org.json.*;

/** Runs on the computer, without a phone: bash android/driver/test/guard.sh */
public final class GuardTest {
    static final String KEY = "00112233445566778899aabbccddeeff"; static final JSONObject[] had = {null};
    /** A text that begins with > is in a text box. */
    static List<Guard.Piece> screen(String... l) { List<Guard.Piece> out = new ArrayList<>(); for (int k = 0; k < l.length; k++) { boolean e = l[k].startsWith(">"); out.add(new Guard.Piece(k, e ? l[k].substring(1) : l[k], e, e ? "box" : "")); } return out; }
    static List<Guard.Piece> page(String title, String... l) { List<Guard.Piece> out = screen(l); if (!title.isEmpty()) out.add(new Guard.Piece(99, title, false, Guard.TITLE)); return out; }
    static void is(Object a, Object b, String why) { if (!Objects.equals(a, b)) throw new AssertionError(why + ": " + a + ", not " + b); }
    static final Set<Integer> NONE = Set.of(), BOX = Set.of(1);
    static Guard came(String t, String... l) throws JSONException { Guard g = first(t); g.before(screen(l), "a"); String[] b = Arrays.copyOf(l, l.length + 1); b[l.length] = t; is(g.look(screen(b), "a"), Set.of(l.length), t); return restart(g); }
    /** As plan6 itself looks for them in what is shown. The same table is tried there. */
    static void stops() {
        Guard.Stops s = new Guard.Stops(List.of("verify your identity", "confirm it's you", "captcha", "verifikasi wajah", "подтвердите вход", "身份验证", "İstanbul KODU")); for (String t : List.of("Verify your identity", "please VERIFY your  identity!", "verifyYourIdentity", "verify_your_identity", "Confirm it’s you", "Confirm its you", "Solve this CAPTCHA", "Verifikasi wajah Anda", "ПОДТВЕРДИТЕ вход", "身份验证 now", "x\nverify your\nidentity", "ВХІД: İstanbul kodu")) is(s.at(t), true, t); for (String t : List.of("Verify your address", "identity verify your", "captchas", "Confirm it", "", "!?", "身份")) is(s.at(t), false, t);
        is(new Guard.Stops(null).at("Next"), true, "nobody said what to look for"); is(new Guard.Stops(List.of()).at("captcha"), false, "the owner wants none"); is(new Guard.Stops(List.of("", "!")).at("x"), false, "no words");
        s = new Guard.Stops(List.of("post", "delete", "send"), List.of("post office", "send feedback", "")); for (String t : List.of("Post", "Delete all of my notes", "The post office will post it", "send feedback, then send", "deletePhoto send")) is(s.at(t), true, t); for (String t : List.of("Post office", "Send feedback", "a post-office", "posts", "")) is(s.at(t), false, t);
        is(new Guard.Stops(List.of("office send"), List.of("post")).at("office post send"), false, "what stood apart is not joined");
    }
    /** It stood outside of a text box. Then a break or a restart, and the page has moved, or another one is open. */
    static void outside() throws JSONException {
        String t = "hunter2secret", x = "something else"; String[] page = {"Ana", "Send", "Back", "Call"};
        Object[][] same = {{new String[]{"Size", "Old", "You: hunter2secret"}, Set.of(2)}, {new String[]{"Chats", "Ana: hunter2secret, ok?", "Bob: see you"}, Set.of(1)}};
        for (Object[] c : same) { Guard g = came(t, page); g.theirs(1, t); is(g.look(screen((String[]) c[0]), "a"), c[1], "still in the clipboard"); is(g.look(screen((String[]) c[0]), "b"), NONE, "another app"); }
        Guard k = came(t, page); k.theirs(1, t); k.theirs(2, x); is(k.look(screen("Chats", "Ana: hunter2secret, ok?"), "a"), BOX, "still known after the next copy");
        Object[][] other = {{new String[]{"Ana", "Back", "Ok", t, "Size"}, Set.of(3)}, {new String[]{"Ana", "Call", "Ok", "You: hunter2secret, 12:45"}, Set.of(3)}, {new String[]{"Chats", "Bob", t}, Set.of(2)}, {new String[]{"Chats", "Bob", "see you"}, NONE}};
        for (Object[] c : other) { Guard g = came(t, page); for (int n = 0; n < 2; n++) { g.theirs(2, x); is(g.look(screen((String[]) c[0]), "a"), c[1], "something else was copied: " + String.join(" ", (String[]) c[0])); g = restart(g); } }
        Guard g = came(t, page); g.theirs(2, x); is(g.look(screen("Ana", "Send", "Back", "Call", "0123456789abc", t), "a"), Set.of(4, 5), "another text is as long"); is(g.look(screen("Chats", t), "a"), BOX, "still not known");
        for (String s : new String[]{"4711", t}) { g = came(s, "12:45:10"); g.theirs(2, x); is(g.look(screen("12:46:10", s), "a"), BOX, s + ": nothing to know the page by"); }
        g = came("4711", page); g.theirs(1, "4711"); is(g.look(screen("Paper", "Printed 4711"), "a"), NONE, "a short one elsewhere"); is(g.look(screen("Ana", "Back", "Ok", "You: 4711"), "a"), Set.of(3), "a short one there");
        g = came(t, page); g.theirs(1, t); g.lend(); is(g.look(screen("Size", "You: hunter2secret"), "a"), NONE, "allowed");
        String[] bad = {"Ana", ">", "Send", "You: hunter2secret"}; g = first(t); g.before(screen("Ana", ">", "Send"), "a"); JSONObject v = g.save(); v.getJSONArray("list").getJSONObject(0).put("at", Guard.now() - 20); g = Guard.load(KEY, v); g.theirs(1, t);
        is(g.look(screen(bad), "a"), Set.of(3), "it came after the break"); is(g.look(screen("Chats", "Ana: hunter2secret"), "a"), BOX, "also on another page"); is(g.look(screen(bad), "a"), Set.of(3), "as long as it can be seen"); is(g.look(screen("Ana", ">", "Send", "Ok"), "a"), NONE, "gone");
    }
    static String[] with(String... x) { List<String> l = new ArrayList<>(List.of("Ana", "Send", "Back", "Call")); l.addAll(List.of(x)); return l.toArray(new String[0]); }
    static Guard at(String t, String came) throws JSONException { Guard g = first(t); g.before(screen(with(">")), "a"); if (came != null) g.look(screen(with(came)), "a"); g = restart(g); g.theirs(2, "quite another thing"); return g; }
    /** The clipboard cannot say whether a text is theirs, so they are asked, once for each place. */
    static void doubts() throws JSONException {
        for (String[] w : new String[][]{{"hunter2secret", "0123456789abc"}, {"blue door over", "harmless text"}}) { String t = w[0], other = w[1];
            Object[][] all = {{t, with(">", other, t), Set.of(5, 6)}, {">" + t, with(">own words"), Set.of(4)}, {null, with(">", other), Set.of(5)}}; for (Object[] c : all) {
                List<Guard.Piece> now = screen((String[]) c[1]); Guard g = at(t, (String) c[0]); is(g.look(now, "a"), c[2], t); is(g.doubt, c[2], "a guess"); is(g.doubtful.size(), 1, "one place"); is(g.look(now, "b"), NONE, "another app"); is(g.doubt, NONE, "nothing is hidden there");
                g.look(now, "a"); g.settle(new HashSet<>(g.doubtful), false, Set.of()); is(g.news, true, "to be stored"); for (int n = 0; n < 3; n++) { is(g.look(now, "a"), c[2], "a no"); is(g.doubt, NONE, "they said it already"); g = restart(g); g.theirs(3, "and one more"); }
                g = at(t, (String) c[0]); g.look(now, "a"); Set<Long> ids = new HashSet<>(g.doubtful), said = new HashSet<>(); for (Guard.Piece p : now) said.add(g.hash(p.text)); g.settle(Set.of(7L), true, said); is(g.look(now, "a"), c[2], "another one"); g.settle(ids, true, said); is(g.look(now, "a"), NONE, "a yes"); is(g.doubt, NONE, "nothing left to ask");
            }
            Guard k = first(t); k.before(screen(with()), "a"); k.look(screen(with(t)), "a"); is(k.look(screen(with(t)), "a"), Set.of(4), "known"); is(k.doubt, NONE, "what is known is not asked about");
        }
    }
    /** They saw a list and said yes to that. What comes up in the same place later was not in it. */
    static void onlyShown() throws JSONException {
        for (String[] w : new String[][]{{"hunter2secret", "0123456789abc", "0123456789abd"}, {"blue door over", "harmless text", "harmless next"}}) { String t = w[0], one = w[1], two = w[2];
            Object[][] all = {{t, with(">", one), with(">", one, two), 6}, {">" + t, with(">own words"), with(">own words and more"), 4}, {null, with(">", one), with(">", two), 5}}; for (Object[] c : all) {
                List<Guard.Piece> now = screen((String[]) c[1]), next = screen((String[]) c[2]); Guard g = at(t, (String) c[0]); is(g.look(now, "a").isEmpty(), false, "hidden"); long shown = g.hash(now.get(now.size() - 1).text); g.settle(new HashSet<>(g.doubtful), true, Set.of(shown));
                for (int n = 0; n < 3; n++) { is(g.look(now, "a"), NONE, "a yes"); is(g.look(next, "a"), Set.of((Integer) c[3]), "that was not in the list"); is(g.doubt.contains((Integer) c[3]) && g.doubtful.size() == 1, true, "they are asked about it"); g.over(); }
                is(g.save().toString().contains(Guard.hex(List.of(shown))), false, "nothing that depends on a text is stored"); g = restart(g); g.theirs(3, "and one more"); is(g.look(now, "a").isEmpty(), false, "after a restart"); is(g.doubtful.size(), 1, "and asked about again");
            }
            Guard g = at(t, t); List<Guard.Piece> l = new ArrayList<>(screen(with(">", one))); l.add(new Guard.Piece(5, "a label", false, "")); is(g.look(l, "a").contains(5), true, "hidden"); Set<Long> ids = new HashSet<>(g.doubtful); g.settle(ids, true, Set.of(g.hash(one))); is(g.look(l, "a").contains(5), true, "its label was not in the list"); g.settle(ids, true, Set.of(g.hash("a label"))); is(g.look(l, "a"), NONE, "both were shown, one after the other");
        }
    }
    /** The agent knows what it wrote itself into a box that it was allowed to see. Anywhere else that would tell whether a text that it tried is the hidden one. */
    static void ownBox() throws JSONException {
        String t = "hunter2secret"; Guard g = first(t); g.before(screen("Ana", ">"), "a"); g.look(screen("Ana", ">" + t), "a"); g = restart(g); g.theirs(2, "quite another thing"); List<Guard.Piece> old = screen("Ana", ">old words"), mine = screen("Ana", ">my new words 1"); Set<Integer> box = Set.of(1); Set<Long> k = Set.of(g.hash("old words"));
        g.wrote("my new words 1"); is(g.look(mine, "a"), box, "not without a yes"); g.look(old, "a"); g.settle(new HashSet<>(g.doubtful), true, k); is(g.look(old, "a"), NONE, "a yes"); is(g.look(mine, "a"), NONE, "its own words"); is(g.look(screen("Ana", ">my new words 12"), "a"), box, "that is more than it wrote"); g.look(mine, "a"); g.over(); is(g.look(mine, "a"), NONE, "the next goal");
        g = restart(g); g.theirs(2, "quite another thing"); g.look(old, "a"); g.settle(new HashSet<>(g.doubtful), true, k); is(g.look(old, "a"), NONE, "a yes"); g.wrote("0other boxother"); is(g.look(List.of(new Guard.Piece(0, "Ana", false, ""), new Guard.Piece(1, "0other boxother", true, "renamed")), "a"), box, "another box");
    }
    /** The owner said yes for their own goals. Another agent does not get to see it, and the yes is still there afterwards. */
    static void ownGoals() throws JSONException {
        String t = "hunter2secret"; Guard g = first(t); g.before(screen("Ana", ">"), "a"); g.look(screen("Ana", ">" + t), "a"); g = restart(g); g.theirs(2, "quite another thing"); List<Guard.Piece> now = screen("Ana", ">old words"); g.look(now, "a"); g.settle(new HashSet<>(g.doubtful), true, Set.of(g.hash("old words"))); is(g.look(now, "a"), NONE, "a yes");
        for (int n = 0; n < 2; n++) { g.own = false; g.over(); is(g.look(now, "a"), Set.of(1), "another agent"); g.own = true; g.over(); is(g.look(now, "a"), NONE, "their own goal"); }
    }
    // The cases that Unstuck found, the same as in guard.rs. A page is its title and what it says.
    static final String[] P = {"Chat - Rina", "Rina", "Send", "Attach", "Call", "Back", "hello there"}, Q = {"Chat", "Rina", "Send", "Call", "hello"}; static final String T = "hunter2secret"; static String[] l(String... x) { return x; }
    /** The boxes: a name, what it holds, and so on. */
    static List<Guard.Piece> pieces(String[] l, String[] more, String... boxes) { List<Guard.Piece> v = new ArrayList<>(); v.add(new Guard.Piece(99, l[0], false, Guard.TITLE)); for (int k = 1; k < l.length; k++) v.add(new Guard.Piece(v.size(), l[k], false, "")); for (String x : more) v.add(new Guard.Piece(v.size(), x, false, "")); for (int k = 0; k < boxes.length; k += 2) v.add(new Guard.Piece(v.size(), boxes[k + 1], true, boxes[k])); return v; }
    /** What of a page is not hidden. */
    static List<String> shown(Guard g, List<Guard.Piece> l) { Set<Integer> h = g.look(l, "a"); List<String> o = new ArrayList<>(); for (Guard.Piece p : l) if (!p.text.isEmpty() && !h.contains(p.of)) o.add(p.text); return o; }
    static void all(Guard g, List<Guard.Piece> l, String why) { List<String> o = new ArrayList<>(); for (Guard.Piece p : l) if (!p.text.isEmpty()) o.add(p.text); for (int n = 0; n < 2; n++) is(shown(g, l), o, why); }
    static void not(Guard g, List<Guard.Piece> l, String x, String why) { for (int n = 0; n < 2; n++) is(shown(g, l).contains(x), false, why); }
    /** A step brought it up, then a restart. The clipboard is as it was, or the system does not say so, or it holds something else. */
    static Guard after(int c, String t, List<Guard.Piece> was, List<Guard.Piece> with) throws JSONException { Guard g = Guard.load(KEY, null); g.theirs(5, t); g.named(77); g.before(was, "a"); if (with != null) is(g.look(with, "a").isEmpty(), false, t); g = restart(g); is(g.asks(), true, "read it"); g.theirs(1, c == 2 ? "something else" : t); g.named(c == 0 ? 77 : c == 1 ? 0 : 78); return g; }
    static Guard q(int c) throws JSONException { return after(c, T, pieces(Q, l(), "m", ""), pieces(Q, l(T), "m", "")); }
    static void cases() throws JSONException {
        String you = "You: " + T, pin = "PIN 4711 for Ana", own = "ownwordshere1", how = "how are you", hi = "hi " + T, pre = "Preview " + T;
        for (int c = 0; c < 3; c++) {
            Guard g = after(c, T, pieces(P, l(), "m", ""), pieces(P, l(T), "m", "")); shown(g, pieces(P, l("Confirm orders"), "m", "")); not(g, pieces(P, l("Confirm orders", T), "m", ""), T, "B1b " + c);
            g = after(c, T, pieces(P, l(how), "a", "", "b", ""), pieces(P, l(how), "a", T, "b", T)); not(g, pieces(P, l(how), "a", own, "b", T), T, "B1c " + c);
            g = after(c, T, pieces(P, l(how), "a", ""), pieces(P, l(how, pre), "a", T)); not(g, pieces(P, l(how, pre), "a", own), pre, "B1d " + c);
            g = after(c, "the PIN is 4711", pieces(P, l("ready")), pieces(P, l("the PIN is 4711"))); shown(g, pieces(P, l("Confirm order"))); not(g, pieces(P, l("the PIN is 4711")), "the PIN is 4711", "B1a " + c);
            g = after(c, "the PIN is 4711", pieces(l("Notes", "Say", "Less", "ready"), l()), pieces(l("Notes", "Say", "Less", "the PIN is 4711"), l())); is(shown(g, pieces(l("(1) Notes", "the PIN is 4711"), l("ok thanks", "Shall we meet tomorrow", "I will bring the cake", "See you"))), List.of("(1) Notes", "ok thanks", "Shall we meet tomorrow", "I will bring the cake", "See you"), "B2a " + c);
            all(after(c, "4711", pieces(P, l(), "m", ""), pieces(P, l("4711"), "m", "")), pieces(Arrays.copyOf(P, 5), l("Shall we meet tomorrow?", "Okay", "Yes", "Delete"), "m", ""), "B2b " + c);
            all(q(c), pieces(Q, l("Open settings", "Ok", "Delete message", "Friday morning", "Buy milk soon"), "m", ""), "B2c " + c); all(q(c), pieces(l("Shop", "Cart", "Confirm orders"), l()), "B2d " + c);
            for (int look = 0; c < 2 && look < 2; look++) { g = q(c); List<Guard.Piece> l = pieces(Q, l(T, you), "m", ""); if (look == 1) g.look(l, "a"); g.lend(); all(g, l, "B2f " + c); }
            for (String x : l("Clock 40", "Swap Paul")) all(after(c, pin, pieces(Q, l()), pieces(Q, l(pin))), pieces(Q, l(x)), "E1 " + c);
            g = after(c, T, pieces(Q, l(), "m", "my draft 1"), pieces(Q, l(), "m", "my draft 1" + T)); String[] tom = {"Chat", "Tom", "Send", "Call", "bye"}; shown(g, pieces(tom, l(), "m", "")); for (int n = 0; n < 2; n++) is(shown(g, pieces(tom, l(), "m", "all my own words")).contains("all my own words"), true, "D1 " + c); not(g, pieces(Q, l(), "m", "my draft 1" + T), "my draft 1" + T, "D1, back " + c);
            not(after(c, T, pieces(P, l(how), "msg", ""), pieces(P, l(how), "msg", hi)), pieces(P, l(how), "message", hi), hi, "D3a " + c); not(after(c, T, pieces(P, l(), "m", ""), null), pieces(P, l(you), "m", ""), you, "D3b, a label " + c); not(after(c, T, pieces(P, l(), "m", own), null), pieces(P, l(), "m", T), T, "D3b, a box " + c); not(after(c, "4711", pieces(P, l(), "m", ""), null), pieces(P, l("4711"), "m", ""), "4711", "D3b, a PIN " + c);
        }
        Guard g = q(2); JSONObject v = g.save(); long old = Guard.now() - 29 * 86_400; v.getJSONArray("list").getJSONObject(0).put("at", old); for (int n = 0; n < 3; n++) { g = Guard.load(KEY, v); g.theirs(1, "something else"); g.look(pieces(l("Shop", "Cart", "Confirm orders", "0123456789abc"), l()), "a"); v = g.save(); is(v.getJSONArray("list").getJSONObject(0).getLong("at"), old, "B2e"); }
        for (String[] c : new String[][]{{"something else", "correcthorse"}, {T, "the blue door"}}) { g = first(c[0]); g.before(pieces(l("Site", "Login"), l(), "pw", c[1]), "a"); g.look(pieces(l("Site", "Login"), l(), "pw", c[0]), "a"); Set<Long> n = stored(g.save()); g.before(pieces(l("Site", "Login"), l(), "pw", c[0]), "a"); n.addAll(stored(g.save())); for (String x : l(c[1], "0" + c[1], "1" + c[1])) is(n.contains(g.hash(x)) || n.contains(g.letterHash(x)), false, "D2 " + c[1]); }
        // Their own draft had as many letters, and what it said is not stored. So it stays hidden until the box is empty.
        g = first("Jakarta"); g.before(screen("Ana", ">Dear Ana", "Send"), "a"); g.look(screen("Ana", ">Jakarta", "Send"), "a"); g = restart(g); is(g.look(screen("Ana", ">Dear Ana", "Send"), "a"), BOX, "as long"); g.look(screen("Ana", ">", "Send"), "a"); is(g.look(screen("Ana", ">Dear Ana", "Send"), "a"), NONE, "it was empty");
    }
    static Guard first(String copied) throws JSONException { Guard g = Guard.load(KEY, null); g.theirs(1, copied); return g; }
    /** The driver ends, and another one gets what plan6 stored. */
    static Guard restart(Guard g) throws JSONException {
        had[0] = new JSONObject(g.save().toString()); is(g.news, false, "all is said"); return Guard.load(KEY, new JSONObject(had[0].toString()));
    }
    static int kept(Guard g) throws JSONException { return g.save().getJSONArray("list").length(); }
    /** Every number that is stored, for somebody who has the whole folder. */
    static Set<Long> stored(JSONObject v) throws JSONException { Set<Long> s = new HashSet<>(); for (String w : v.toString().split("[^0-9a-f]+")) if (w.length() >= 16 && w.length() % 16 == 0) s.addAll(Guard.numbers(w)); return s; }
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
        for (Object[] c : new Object[][]{{"list", 1}, {"list", JSONObject.NULL}}) is(refused(KEY, new JSONObject(v.toString()).put((String) c[0], c[1])), true, "bad " + c[0]);
        for (Object[] c : new Object[][]{{0, "keys", "0011"}, {0, "long", 0}, {0, "loose", "00"}, {1, "place", "x"}, {0, "app", "z"}, {0, "at", "now"}, {1, "boxes", "0011223344556677"}, {1, "like", "?"}}) { JSONObject b = new JSONObject(v.toString()), e = b.getJSONArray("list").getJSONObject((int) c[0]); if ((int) c[0] == 1 && !c[1].equals("place")) e = e.getJSONObject("late"); e.put((String) c[1], c[2]); is(refused(KEY, b), true, "bad " + c[1]); }
        // Somebody with the whole folder, who even guesses right, cannot find that out.
        for (String t : new String[]{"Dear Ana, the code for the door is 4711 and the key lies under the blue pot next to the stairs", "k7#Qz9!xR2vb", "4711", "hunter2secret", "correct horse battery"}) {
            g = first(t); String[] was = {"Note", t, ">Dear Ana ", ">"}, bad = {"Note", t, ">Dear Ana " + t, ">" + t, t + " - Notes"}; List<JSONObject> all = new ArrayList<>(); g.before(screen(was), "my.app"); all.add(g.save()); g.look(screen(bad), "my.app"); all.add(g.save()); g.over(); g.before(screen(bad), "my.app"); all.add(g.save());
            for (JSONObject o : all) { Set<Long> n = stored(o); is(o.toString().length() < 3000, true, "small"); for (String l : new String[]{t, t.toLowerCase(), t.toLowerCase().replaceAll("[^a-z0-9]", ""), t.toLowerCase().replaceAll("[ -]", "")}) for (int b = 0; b < l.length(); b++) for (int e = b + 1; e <= l.length(); e++) for (String x : new String[]{"", "0", "1", "dearana", "1Dear Ana ", "box "}) is(n.contains(g.hash(x + l.substring(b, e))), false, x + l.substring(b, e) + " can be tried"); }
        }
        List<String> two = new ArrayList<>(); for (String t : new String[]{"the PIN is 4711", "his age is 0815"}) { g = first(t); g.before(screen("Note", t, ">Dear Ana "), "a"); g.look(screen("Note", t, ">Dear Ana " + t), "a"); g.before(screen("Note", t, ">Dear Ana "), "a"); v = g.save(); two.add(v.toString().replaceAll("\"(id|at)\":\"?[0-9a-f]+\"?", "")); } is(two.get(0), two.get(1), "the same whatever the letters are");
        String huge = "some words of 9 letters or so. ".repeat(10_000); g = first(huge); g.before(screen("Note", ">hi "), "a"); g.look(screen("Note", ">hi " + huge), "a"); is(g.save().toString().length() < 1000, true, "a long one takes no more room");
        // A box stays hidden as a whole while nobody knows what it says.
        for (String t : new String[]{"4711", "hunter2secret", "Surabaya", "the PIN is 4711"}) {
            for (String now : new String[]{">Dear Ana " + t + " and more", ">Hi " + t, ">" + t.substring(0, 3), ">own words of theirs"}) { g = first(t); g.before(screen("Ana", ">Dear Ana ", "Send"), "a"); g.look(screen("Ana", ">Dear Ana " + t, "Send"), "a"); g = restart(g); is(g.look(screen("Ana", now, "Send"), "a"), BOX, now); g = restart(g); is(g.look(screen("Ana", now, "Send"), "a"), BOX, now + ", once more"); is(g.look(screen("Ana", ">Dear Ana ", "Send"), "a"), NONE, t + ": just as before"); is(kept(g), 0, now); }
            g = first(t); g.before(screen("Ana", ">", "Send"), "a"); g.look(screen("Ana", ">" + t, "Send"), "a"); g = restart(g); is(g.look(screen("Bob", ">", "Send"), "a"), NONE, "another chat"); is(g.look(screen("Ana", ">" + t, "Send"), "a"), BOX, t + ": it was in the other chat"); is(g.look(screen("Ana", ">my own", "Send"), "a"), NONE, t + ": and now it is known");
        }
        g = first("hunter2secret"); g.before(screen("Ana", ">", "Send"), "a"); g.look(screen("Ana", ">hunter2secret", "Send"), "a"); String[] sent = {"Ana", ">", "Send", "hunter2secret"}; is(g.look(screen(sent), "a"), Set.of(3), "sent"); g = restart(g); is(g.look(screen(sent), "a"), Set.of(3), "sent, then a restart"); is(g.look(screen("Chats", "Ana: hunter2secret"), "a"), BOX, "known again");
        outside(); cases();
        g = first("4938"); g.before(screen("Code", ">", ">", ">", ">"), "a"); g.look(screen("Code", ">4", ">9", ">3", ">8"), "a"); g = restart(g); is(g.look(screen("Code", ">4", ">9", ">3", ">8"), "a"), Set.of(1, 2, 3, 4), "a box for each digit"); is(Guard.part("Dear Ana, it's 47-11!", false, new int[]{7, 7, 0}), "it's 47-11", "letters of it"); is(Guard.part("👍 👍ok", true, new int[]{1, 2, 1}), "👍o", "signs of it");
        // What came after the end is known by the change.
        String code = "the code for the door is 4711 and more"; Object[][] came = {{new String[]{"Note", ">hi ", "x"}, NONE}, {new String[]{"Note", ">", "x"}, NONE}, {new String[]{"Note", ">hi the code f", "x"}, BOX}, {new String[]{"Note", ">hi ", "x", code}, Set.of(3)}, {new String[]{"Note", ">hi ", "x", "another line"}, NONE}, {new String[]{"Paste here", ">thecodeforthedooris4711andmore"}, BOX}};
        for (Object[] c : came) { g = first(code); g.before(screen("Note", ">hi ", "x"), "a"); for (int n = 0; n < 2; n++) { g = restart(g); is(g.look(screen((String[]) c[0]), "a"), c[1], String.join(" ", (String[]) c[0])); } }
        for (int n = 0; n < 2; n++) { g = first(code); g.before(screen("Ana", "Send", "Back", "Call", ">hi "), "a"); v = g.save(); v.getJSONArray("list").getJSONObject(0).put("at", Guard.now() - 20); g = Guard.load(KEY, v); g.look(n == 0 ? screen("Send", "Back", ">hi ") : screen("Bob", "Send", "Back", "Call", ">hi "), "a"); is(kept(g), n, n == 0 ? "a keyboard hides the rest of the page" : "another chat"); if (n == 1) is(g.look(screen("Ana", "Send", code, "Call", ">hi "), "a"), Set.of(2), "in place of another text"); }
        // From an older plan6, which did not store how much there was: only for this driver what it held.
        g = first(code); g.before(screen("Note", ">hi "), "a"); v = g.save(); JSONObject o = v.getJSONArray("list").getJSONObject(0); String b0 = o.getJSONObject("late").getString("boxes"); long hi = g.letterHash("hi"); o.put("place", "").getJSONObject("late").put("boxes", b0.substring(0, 16) + "f".repeat(16) + Guard.hex(List.of(hi)));
        is(Guard.load(KEY, v).look(screen("Note", ">hi "), "a"), NONE, "as it was"); is(Guard.load(KEY, v).look(screen("Note", ">hi 4711"), "a"), BOX, "changed"); v = Guard.load(KEY, v).save(); is(stored(v).contains(hi), false, "not stored again"); is(Guard.load(KEY, v).look(screen("Note", ">hi "), "a"), BOX, "not known any more");
        // What was marked has letters in common with it, or the app wrote it another way, or a limit cut something off.
        for (String[] c : new String[][]{{"PIN 4711", "Dear Paul", "Dear PIN 4711", "the same letter in front"}, {"4711 for Ana", "Dear Bea", "Dear 4711 for Ana", "behind"}, {"PIN 4711 is it, Pal", "Dear Paul", "Dear PIN 4711 is it, Pal", "on both sides"}, {"PIN 4711", "PIN 4712", "PIN 4711", "all but one"}, {"PIN 4711", "PIN 4711 and more", "PIN 4711", "it was there already, in a longer text"}, {"it's \"4711\" - ok...", "Dear Ana ", "Dear Ana it’s “4711” — ok…", "curly quotes"}, {"1234567", "", "1,234,567", "commas"}, {"34567", "12", "1,234,567", "commas over all of it"}, {"1234567", "19", "1.234.567", "dots, over the same digit"}, {"the PIN is 4711", "Dear tom", "Dear the PIN i", "cut by a limit, over the same letter"}, {"PIN 4711", "Dear Ana, thanks", "Dear PIN 4711Ana, th", "their end is cut off"}, {"👍 4711", "Dear Ana", "👍 4711 Dear Ana", ""}}) is(put(c) != null, true, c[3] + ": " + c[2]);
        for (String[] c : new String[][]{{"PIN 4711", "Dear Paul", "Dear PIN 4711 and more"}, {"PIN 4711", "Dear Paul", "Dear Bob PIN 4711"}, {"PIN 4711", "Dear Paul", "Dear PIN 4711👍"}, {"1234567", "1", "1,234,5678"}, {"PIN 4711", "Dear Paul, thanks", "Dear PIN 4711, hugs"}}) is(put(c) != null, false, c[2]);
        String big = "4711 abc ".repeat(9000); is(put(big, "", big.substring(0, 50_000)) != null, true, "a part of a long one"); long t = System.nanoTime(); put("a".repeat(9000), "a".repeat(20_000), "a".repeat(9000) + "b" + "a".repeat(9000)); is(System.nanoTime() - t < 2_000_000_000L, true, "quick");
        g = first("Peter"); g.before(screen(">Dear Paul"), "a"); is(g.look(screen(">Dear Peter"), "a"), Set.of(0), "a word over another that begins the same"); g = first("Peter"); g.before(screen(">Dear Peter x"), "a"); is(g.look(screen(">Dear Peter"), "a"), NONE, "it was there");
        // A year, for example, is on many pages. On another one it is not what they copied.
        for (String x : new String[]{"2026", "4711a", "28.12.2026"}) {
            boolean less = x.length() < 8; String[] site = {"Back", "Reload", "Bookmarks", ">", "Order of a table", "Year"}, with = {"Back", "Reload", "Bookmarks", ">" + x, "Order of a table", "Year", "Since " + x}, other = {"Back", "News of the town", "Printed " + x, "Read more", "Bookmarks", ">"}, put = {"Back", "News of the town", "Printed", "Read more", "Bookmarks", ">" + x};
            for (int n = 0; n < 2; n++) {
                g = first(x); g.before(page("Shop", site), "a"); is(g.look(page("Shop", with), "a"), Set.of(3, 6), x); g.over(); if (n == 1) { g = restart(g); g.theirs(1, x); }
                is(g.look(page("Shop", with), "a"), Set.of(3, 6), x + ": the same page"); is(g.look(page("Paper", other), "a"), less ? NONE : Set.of(2), x + ": another page"); is(g.look(page("Shop", with), "a"), Set.of(3, 6), x + ": back again");
                g.before(page("Shop", with), "a"); is(g.look(page("Paper", other), "a"), less ? NONE : Set.of(2), x + ": after a tap"); is(less && g.came, false, x + ": nothing to ask about"); g.over(); g.before(page("Paper", other), "a"); is(g.look(page("Paper", put), "a"), Set.of(5), x + ": put in again somewhere else");
            }
            // The page scrolls bit by bit, and what came up goes with it.
            g = first(x); g.before(page("Shop", site), "a"); g.look(page("Shop", with), "a"); g.over(); String[][] roll = {{"Back", "Order of a table", "Year", "Since " + x, "Colour"}, {"Order of a table", "Year", "Since " + x, "Colour", "Size"}, {"Since " + x, "Colour", "Size", "Order"}}; for (int n = 0; n < 3; n++) is(g.look(page(n == 0 ? "Shop" : "", roll[n]), "a"), Set.of(new int[]{3, 2, 0}[n]), x + ": scrolled " + n);
            g = first(x); g.before(page("Shop", site), "a"); g.look(page("Shop", with), "a"); is(g.look(page("Shop", "Back", "Size", "Since " + x, "Order"), "a"), Set.of(2), x + ": scrolled far, with the same title");
            g = first(x); g.before(screen("Menu", "Pay", ">"), "a"); g.look(screen("Menu", "Pay", ">" + x, "Is it " + x + "?"), "a"); is(g.look(screen("Menu", "Till " + x, "Open", "Closed"), "a"), less ? NONE : BOX, x + ": another page of an app without titles");
        }
        // The next page is there before its title is.
        String[] bar = {"Back", "Reload", "Bookmarks", ">", "Order", "Size", "Colour", "Year"}; g = first("2026"); g.before(page("Shop", bar), "a"); g.look(page("Shop", "Back", "Reload", "Bookmarks", ">2026", "Order", "Size", "Colour", "Year"), "a"); g.over(); g.before(page("Shop", bar), "a"); g.look(page("Shop", "Back", "Reload", ">", "News of the town", "Printed 2026", "Read more"), "a"); is(g.came, false, "nothing to ask about");
        // A box that is on every page, such as the one for searching, still holds it on the next one.
        g = first("2026"); g.before(page("Shop", bar), "a"); g.look(page("Shop", "Back", "Reload", "Bookmarks", ">2026", "Order", "Size", "Colour", "Year"), "a"); g.over(); for (String[] l : new String[][]{{"Back", "Reload", "Bookmarks", ">2026", "News"}, {"Back", "Reload", "Bookmarks", ">2026", "News", "Printed 2026", "Read more"}}) is(g.look(page("News", l), "a"), Set.of(3), "only the box");
        g = first("4711"); g.before(screen("Pay", ">"), "a"); is(g.look(screen("Paste this?", "4711"), "a"), BOX, "the first time it counts wherever it comes up");
        // Time goes by.
        g = first("hunter2secret"); g.before(screen("Note", ">"), "a"); Guard h = first("hunter2secret"); h.before(screen("Note", ">"), "a"); h.before(screen("Map"), "b"); Guard i = restart(g), u = first("hunter2secret"); is(u.may(), false, "no step yet"); u.before(screen("Note", ">"), "a"); Thread.sleep(Guard.LATE + 1200); is(g.due(), 0L, "now"); g.look(screen("Note", ">"), "a"); is(g.due(), -1L, "looked"); is(g.save().getJSONArray("list").length(), 0, "nothing came, so there is nothing to remember");
        h.look(screen("Map"), "b"); is(h.due(), -1L, "nothing to look for now"); is(h.look(screen("Note", ">hunter2secret"), "a"), BOX, "in the app that was left"); is(i.due(), -1L, "nobody has looked yet"); is(i.look(screen("Note", ">"), "a"), NONE, "after a restart"); is(kept(i), 0, "nothing came, so nothing is kept"); is(i.look(screen("Note", ">hunter2secret"), "a"), NONE, "it did not come, so this is theirs");
        // A page that says nothing to the driver, although a person sees it. It may show the text at any time, also when nobody looks for it any more.
        List<Guard.Piece> none = page("", "Back"); u.unread = true; u.look(none, "a"); u.look(none, "a"); is(u.may(), true, "it was never seen to be gone"); u.over(); u.look(none, "a"); is(u.may(), true, "another goal"); u.unread = false; u.look(screen("Map"), "b"); is(u.may(), false, "another app"); u.unread = true; u.look(none, "a"); is(u.may(), true, "back again");
        u = restart(u); u.unread = true; u.look(none, "a"); is(u.may(), true, "after a restart"); u.unread = false; u.look(screen("Note", ">"), "a"); is(u.may(), false, "the page can be read again, and it is not there");
        doubts(); onlyShown(); ownBox(); ownGoals(); stops();
        System.out.println("ALL PASS");
    }
}
