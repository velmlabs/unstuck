package plan6;

import java.io.PrintStream;

/** Says what was copied last. Android tells that only to an app that is in front and to the user "shell", so a driver that runs as root asks through this. */
public final class Clip {
    public static void main(String[] args) throws Exception {
        PrintStream out = System.out; System.setOut(System.err); String say;
        try {
            // Android goes by the user that the program was started as. One that only became "shell" later is refused, and what was copied is thrown away.
            if (android.os.Process.myUid() == 0) { android.system.Os.setgid(2000); android.system.Os.setuid(2000); java.util.List<String> env = new java.util.ArrayList<>(); for (java.util.Map.Entry<String, String> e : System.getenv().entrySet()) env.add(e.getKey() + "=" + e.getValue()); android.system.Os.execve("/system/bin/app_process", new String[]{"app_process", "/", "plan6.Clip"}, env.toArray(new String[0])); }
            say = "=" + Driver.clipped(); } catch (Throwable e) { Throwable c = e.getCause() != null ? e.getCause() : e; say = "!" + (c.getMessage() == null ? c.toString() : c.getMessage()); }
        out.write(say.getBytes("UTF-8")); out.flush(); System.exit(0);
    }
}
