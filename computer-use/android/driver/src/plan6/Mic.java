package plan6;

import android.media.*;
import android.media.audiopolicy.*;
import android.os.*;
import java.nio.ByteBuffer;
import java.util.*;

/** Speaks into the phone's microphone: apps that record hear what is played here, and silence before and after it. */
final class Mic implements AutoCloseable {
    static final int RATE = 48000, MOST = 120, START_MS = 8000;
    private static final int[] SOURCES = {MediaRecorder.AudioSource.DEFAULT, MediaRecorder.AudioSource.MIC, MediaRecorder.AudioSource.CAMCORDER, MediaRecorder.AudioSource.VOICE_RECOGNITION, MediaRecorder.AudioSource.VOICE_COMMUNICATION, MediaRecorder.AudioSource.UNPROCESSED, MediaRecorder.AudioSource.VOICE_PERFORMANCE};
    private static Mic open;
    private final AudioPolicy policy; private final AudioTrack track; private final Object lock = new Object(); private short[] sound; private int at; private long begun; private volatile boolean closed;

    private Mic() throws Exception {
        AudioMixingRule.Builder rule = new AudioMixingRule.Builder().setTargetMixRole(AudioMixingRule.MIX_ROLE_INJECTOR); for (int s : SOURCES) rule.addMixRule(AudioMixingRule.RULE_MATCH_ATTRIBUTE_CAPTURE_PRESET, new AudioAttributes.Builder().setInternalCapturePreset(s).build());
        AudioFormat f = new AudioFormat.Builder().setSampleRate(RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build();
        android.media.audiopolicy.AudioMix mix = new android.media.audiopolicy.AudioMix.Builder(rule.build()).setFormat(f).setRouteFlags(android.media.audiopolicy.AudioMix.ROUTE_FLAG_LOOP_BACK).build();
        policy = new AudioPolicy.Builder(Ear.context()).addMix(mix).setLooper(Looper.getMainLooper()).build();
        int r = (int) hidden("registerAudioPolicyStatic", policy); if (r != 0) throw new Driver.Refused("no_microphone", "Android does not let its microphone be used (" + r + ")");
        AudioTrack t = null; try { t = policy.createAudioTrackSource(mix); } catch (RuntimeException e) { hidden("unregisterAudioPolicyAsyncStatic", policy); throw e; } track = t; if (track == null) { hidden("unregisterAudioPolicyAsyncStatic", policy); throw new Driver.Refused("no_microphone", "Android gave no way into its microphone"); }
        track.play(); new Thread(this::feed, "mic").start();
    }
    private static Object hidden(String name, AudioPolicy p) throws Exception { java.lang.reflect.Method m = AudioManager.class.getDeclaredMethod(name, AudioPolicy.class); m.setAccessible(true); return m.invoke(null, p); }
    /** The one that is in use, or a new one. */
    static synchronized Mic open() throws Exception { if (Build.VERSION.SDK_INT < 30) throw new Driver.Refused("no_microphone", "speaking needs Android 11 or later"); if (open == null || open.closed) open = new Mic(); return open; }
    static synchronized void shut() { if (open != null) open.close(); open = null; }

    /** Twenty milliseconds at a time, for as long as an app may record. */
    private void feed() {
        short[] b = new short[RATE / 50 * 2];
        while (!closed) {
            Arrays.fill(b, (short) 0);
            synchronized (lock) { if (sound != null) { if (at == 0) begun = SystemClock.uptimeMillis(); int n = Math.min(b.length, sound.length - at); System.arraycopy(sound, at, b, 0, n); at += n; if (at >= sound.length) { sound = null; lock.notifyAll(); } } }
            int n = track.write(b, 0, b.length); if (n < 0) break; if (n == 0) SystemClock.sleep(20);
        }
        try { track.release(); hidden("unregisterAudioPolicyAsyncStatic", policy); } catch (Throwable e) { System.err.println("the microphone stays open: " + e); }
        closed = true; synchronized (lock) { lock.notifyAll(); }
    }
    @Override public void close() { closed = true; }
    /** Plays it, and comes back when it is over. False when the app stopped recording before that. */
    boolean play(short[] pcm) throws Exception {
        synchronized (lock) { at = 0; sound = pcm; }
        for (int quiet = 0; ; ) { synchronized (lock) { if (sound == null || closed) return !closed; lock.wait(250); } quiet = recording() ? 0 : quiet + 1; if (quiet >= 4) { synchronized (lock) { boolean over = sound == null; sound = null; return over; } } }
    }
    /** Some app records from the microphone now. */
    static boolean recording() throws Exception {
        for (AudioRecordingConfiguration c : IAudioService.Stub.asInterface(ServiceManager.getService("audio")).getActiveRecordingConfigurations()) for (int s : SOURCES) if (c.getClientAudioSource() == s) return true; return false;
    }
    static boolean await(long ms) throws Exception { for (long end = SystemClock.uptimeMillis() + ms; !recording(); SystemClock.sleep(50)) if (SystemClock.uptimeMillis() > end) return false; return true; }

    /** The sound of any file that Android can play, as it goes into the microphone. Null when it has none. */
    static short[] sound(String file) throws Exception {
        MediaExtractor x = new MediaExtractor(); MediaCodec c = null;
        try {
            x.setDataSource(file); MediaFormat f = track(x, "audio/"); if (f == null) return null; c = MediaCodec.createDecoderByType(f.getString(MediaFormat.KEY_MIME)); c.configure(f, null, null, 0); c.start();
            int rate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE), ch = f.getInteger(MediaFormat.KEY_CHANNEL_COUNT); short[] all = new short[1 << 18]; int n = 0; MediaCodec.BufferInfo i = new MediaCodec.BufferInfo(); boolean end = false; long limit = SystemClock.uptimeMillis() + 30000;
            while (SystemClock.uptimeMillis() < limit) {
                if (!end) end = give(x, c);
                int o = c.dequeueOutputBuffer(i, 10000); if (o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) { MediaFormat g = c.getOutputFormat(); rate = g.getInteger(MediaFormat.KEY_SAMPLE_RATE); ch = g.getInteger(MediaFormat.KEY_CHANNEL_COUNT); if (g.containsKey(MediaFormat.KEY_PCM_ENCODING) && g.getInteger(MediaFormat.KEY_PCM_ENCODING) != AudioFormat.ENCODING_PCM_16BIT) throw new Driver.Refused("bad_file", "the sound in this file has a form that is not supported"); }
                if (o < 0) continue; ByteBuffer b = c.getOutputBuffer(o); b.position(i.offset); b.limit(i.offset + i.size); java.nio.ShortBuffer s = b.order(java.nio.ByteOrder.nativeOrder()).asShortBuffer(); int k = s.remaining(); if (n + k > all.length) all = Arrays.copyOf(all, Math.max(all.length * 2, n + k)); s.get(all, n, k); n += k; c.releaseOutputBuffer(o, false);
                if ((i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) return stereo(all, n, rate, ch); if (n > (long) rate * ch * MOST) throw new Driver.Refused("too_long", "it is longer than " + MOST + " seconds");
            }
            throw new Driver.Refused("bad_file", "the sound in this file could not be read in time");
        } catch (java.io.IOException | IllegalStateException | IllegalArgumentException e) { throw new Driver.Refused("bad_file", "the sound in this file cannot be read"); }
        finally { if (c != null) c.release(); x.release(); }
    }
    static MediaFormat track(MediaExtractor x, String kind) { for (int i = 0; i < x.getTrackCount(); i++) { MediaFormat f = x.getTrackFormat(i); if (f.getString(MediaFormat.KEY_MIME).startsWith(kind)) { x.selectTrack(i); return f; } } return null; }
    /** Hands the next piece to the decoder. True when that was the last. */
    static boolean give(MediaExtractor x, MediaCodec c) {
        int k = c.dequeueInputBuffer(10000); if (k < 0) return false; int n = x.readSampleData(c.getInputBuffer(k), 0); if (n < 0) { c.queueInputBuffer(k, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); return true; }
        c.queueInputBuffer(k, 0, n, x.getSampleTime(), 0); x.advance(); return false;
    }
    /** Two channels at our rate. */
    static short[] stereo(short[] s, int n, int rate, int ch) {
        int in = n / ch, out = (int) ((long) in * RATE / rate); short[] o = new short[out * 2]; if (in == 0) return o;
        for (int i = 0; i < out; i++) { double p = (double) i * rate / RATE; int a = Math.min((int) p, in - 1), b = Math.min(a + 1, in - 1); double f = p - a; for (int k = 0; k < 2; k++) { int c = Math.min(k, ch - 1); o[i * 2 + k] = (short) Math.round(s[a * ch + c] * (1 - f) + s[b * ch + c] * f); } }
        return o;
    }
}
