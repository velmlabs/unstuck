package plan6;

import android.content.*;
import android.media.*;
import android.os.*;
import android.os.Process;
import android.util.Base64;
import java.io.ByteArrayOutputStream;
import java.util.concurrent.*;
import org.json.JSONObject;

/** Records what the phone itself plays, never a microphone. The phone is silent for others meanwhile. */
final class Ear {
    static final int RATE = 48000, LESS = 3, SILENT = 65, START_MS = 4000; // the model gets 16000 a second, one channel
    private static Context context;

    /** `ms` of sound. With `wait` it begins where something can be heard, and is empty when nothing was. */
    static JSONObject listen(int ms, boolean wait) throws Exception { return listen(ms, wait, 0, null); }
    interface Start { void go() throws Exception; }
    /** The same, but it also ends after `still` milliseconds without a sound, and `start` is what makes the phone play. */
    static JSONObject listen(int ms, boolean wait, int still, Start start) throws Exception {
        if (Build.VERSION.SDK_INT < 31) throw new Driver.Refused("no_sound", "listening needs Android 12 or later");
        AudioRecord r = null; short[] all = new short[RATE / LESS * (ms / 100) / 10]; int n = 0, peak = 0, loud = 0;
        // What plays at volume zero cannot be heard here either. The recording has a volume of its own, which counts only once it runs. Nobody else hears it meanwhile.
        AudioManager a = (AudioManager) context().getSystemService(Context.AUDIO_SERVICE); int music = AudioManager.STREAM_MUSIC; boolean off = a != null && a.getStreamVolume(music) == 0;
        try {
            try {
                r = new AudioRecord.Builder().setContext(context()).setAudioSource(MediaRecorder.AudioSource.REMOTE_SUBMIX).setBufferSizeInBytes(RATE * 4)
                    .setAudioFormat(new AudioFormat.Builder().setSampleRate(RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build()).build();
                r.startRecording();
            } catch (UnsupportedOperationException | IllegalStateException | SecurityException e) { throw new Driver.Refused("no_sound", "Android does not let its sound be recorded: " + e.getMessage()); }
            if (r.getRecordingState() != AudioRecord.RECORDSTATE_RECORDING) throw new Driver.Refused("no_sound", "Android did not start the recording"); louder(a); if (start != null) start.go();
            short[] b = new short[LESS * 2 * 800]; long begin = SystemClock.uptimeMillis(), end = begin + ms + START_MS + 3000;
            while (n < all.length && SystemClock.uptimeMillis() < end) {
                if (peak < SILENT) louder(a);
                int got = 0; while (got < b.length) { int k = r.read(b, got, b.length - got); if (k <= 0) throw new Driver.Refused("no_sound", "the recording broke off (" + k + ")"); got += k; }
                for (int i = 0; i < got && n < all.length; i += LESS * 2) { int s = 0; for (int k = 0; k < LESS * 2; k++) s += b[i + k]; s /= LESS * 2; peak = Math.max(peak, Math.abs(s)); if (Math.abs(s) >= SILENT) loud = n; all[n++] = (short) s; }
                // A preview may need a while to load. Nothing is kept until it can be heard.
                if (wait && peak < SILENT) { n = 0; if (SystemClock.uptimeMillis() - begin > START_MS) break; }
                if (still > 0 && peak >= SILENT && n - loud > RATE / LESS / 1000 * still) break;
            }
        } finally { if (off) a.setStreamVolume(music, 0, 0); /* only then: zero for the recording alone would mute the speaker too */ if (r != null) r.release(); }
        return new JSONObject().put("wav", Base64.encodeToString(wav(all, n, peak), Base64.NO_WRAP)).put("peak", peak / 32768.0);
    }
    /** Turn the volume up if it is zero. */
    private static void louder(AudioManager a) { int music = AudioManager.STREAM_MUSIC; if (a != null && a.getStreamVolume(music) == 0) a.setStreamVolume(music, Math.max(1, a.getStreamMaxVolume(music) / 3), 0); }
    /** As a WAV file. The phone's volume may be low, so it is made louder. */
    static byte[] wav(short[] s, int n, int peak) {
        double up = peak < SILENT ? 1 : Math.max(1, 23000.0 / peak); ByteArrayOutputStream o = new ByteArrayOutputStream(44 + n * 2); int rate = RATE / LESS;
        text(o, "RIFF"); num(o, 36 + n * 2, 4); text(o, "WAVEfmt "); num(o, 16, 4); num(o, 1, 2); num(o, 1, 2); num(o, rate, 4); num(o, rate * 2, 4); num(o, 2, 2); num(o, 16, 2); text(o, "data"); num(o, n * 2, 4);
        for (int i = 0; i < n; i++) num(o, (int) Math.round(s[i] * up), 2);
        return o.toByteArray();
    }
    private static void text(ByteArrayOutputStream o, String t) { for (char c : t.toCharArray()) o.write(c); }
    private static void num(ByteArrayOutputStream o, int v, int bytes) { for (int i = 0; i < bytes; i++) o.write(v >> 8 * i); }

    /** Android wants to know who records. We are no app, so we answer with the name that belongs to our user. */
    static Context context() throws Exception {
        if (context != null) return context;
        FutureTask<Context> t = new FutureTask<>(() -> android.app.ActivityThread.systemMain().getSystemContext()); new Handler(Looper.getMainLooper()).post(t); Context c = t.get(10, TimeUnit.SECONDS);
        String who = Process.myUid() == 0 ? "android" : "com.android.shell";
        return context = new ContextWrapper(c) {
            @Override public String getPackageName() { return who; }
            @Override public String getOpPackageName() { return who; }
            @Override public AttributionSource getAttributionSource() { return new AttributionSource.Builder(Process.myUid()).setPackageName(who).build(); }
        };
    }
}
