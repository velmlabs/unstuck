package plan6;

import java.io.PrintStream;
import org.json.JSONObject;

/** Says what was copied last, when and by which app. Android tells that only to an app that is in front and to the user "shell", so a driver that runs as root asks through this.
 *  Each line that comes in is a question: "stamp" is answered without the text, "text" with it, "all" with it even if it is marked as secret, which is only for the guard. */
public final class Clip {
    public static void main(String[] args) throws Exception {
        PrintStream out = System.out; System.setOut(System.err);
        // Android goes by the user that the program was started as. One that only became "shell" later is refused, and what was copied is thrown away.
        if (android.os.Process.myUid() == 0) { android.system.Os.setgid(2000); android.system.Os.setuid(2000); java.util.List<String> env = new java.util.ArrayList<>(); for (java.util.Map.Entry<String, String> e : System.getenv().entrySet()) env.add(e.getKey() + "=" + e.getValue()); android.system.Os.execve("/system/bin/app_process", new String[]{"app_process", "/", "plan6.Clip"}, env.toArray(new String[0])); }
        java.io.BufferedReader in = new java.io.BufferedReader(new java.io.InputStreamReader(System.in, "UTF-8"));
        for (String q; (q = in.readLine()) != null; ) { out.write((answer(q) + "\n").getBytes("UTF-8")); out.flush(); }
        System.exit(0);
    }
    static JSONObject answer(String q) throws Exception {
        try { return !q.equals("stamp") ? new JSONObject().put("text", Driver.clipped(q.equals("all"))) : Driver.stamped(); }
        catch (Driver.Refused e) { return new JSONObject().put("error", e.code).put("why", e.getMessage()); }
        catch (Throwable e) { Throwable c = e.getCause() != null ? e.getCause() : e; return new JSONObject().put("error", "no_clip").put("why", c.getMessage() == null ? c.toString() : c.getMessage()); }
    }
}
