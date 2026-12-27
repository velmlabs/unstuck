package plan6;

import android.media.*;
import android.os.*;
import java.io.File;
import java.nio.*;
import java.util.*;

/** Records the screen as a video, with what the phone itself plays, never a microphone. The phone is silent for others meanwhile. */
final class Tape {
    static final int MOST = 180, RATE = 48000; static final String FILE = "/data/local/tmp/plan6-lent-tape.mp4"; private static final String PART = "/data/local/tmp/plan6-lent-tape.part.mp4";
    private static Tape now;
    private final java.lang.Process screen; private final Thread ear; private volatile boolean over, heard; private volatile String silent; /** A notification or the open shade was in the picture. */ private volatile boolean covered; private volatile int peak; private final long begun;
    private static final class Bit { byte[] b; long us; }
    private final List<Bit> sound = new ArrayList<>(); private MediaFormat format; private long first = Long.MIN_VALUE;

    private Tape(int seconds, java.util.function.BooleanSupplier strange) throws Exception {
        new File(PART).delete(); new File(FILE).delete(); begun = SystemClock.uptimeMillis();
        ear = new Thread(this::hear, "tape"); if (Build.VERSION.SDK_INT < 31) silent = "recording sound needs Android 12 or later"; else { ear.start(); for (int k = 0; k < 60 && !heard && silent == null; k++) SystemClock.sleep(50); }
        screen = new ProcessBuilder("screenrecord", "--time-limit", String.valueOf(seconds), "--bit-rate", "8000000", PART).redirectErrorStream(true).redirectOutput(new File("/dev/null")).start();
        for (int k = 0; k < 100 && new File(PART).length() == 0; k++) { if (gone()) { over = true; throw new Driver.Refused("no_recording", "Android's own screen recorder does not run on this phone"); } SystemClock.sleep(30); }
        new Thread(() -> { while (!over && !gone()) { try { covered |= strange.getAsBoolean(); } catch (RuntimeException e) { System.err.println("windows: " + e); } SystemClock.sleep(200); } }, "tape-eye").start();
    }
    private boolean gone() { try { screen.exitValue(); return true; } catch (IllegalThreadStateException e) { return false; } }
    /** Like Ctrl-C. Only then does Android's recorder complete its file. */
    private void finish() throws Exception { java.lang.reflect.Field f = screen.getClass().getDeclaredField("pid"); f.setAccessible(true); if (!gone()) android.os.Process.sendSignal(f.getInt(screen), 2); }
    static synchronized void start(int seconds, java.util.function.BooleanSupplier strange) throws Exception { drop(); now = new Tape(Math.max(1, Math.min(MOST, seconds)), strange); }
    static synchronized void away() { if (now != null) drop(); }
    /** Give it up. Nothing of it stays. */
    static synchronized void drop() { Tape t = now; now = null; if (t != null) { t.over = true; t.screen.destroy(); try { t.screen.waitFor(5, java.util.concurrent.TimeUnit.SECONDS); t.ear.join(3000); } catch (InterruptedException e) { /* then so */ } } new File(PART).delete(); new File(FILE).delete(); }
    static synchronized org.json.JSONObject stop() throws Exception {
        Tape t = now; if (t == null) throw new Driver.Refused("no_recording", "nothing is being recorded"); now = null;
        try {
            t.finish(); if (!t.screen.waitFor(10, java.util.concurrent.TimeUnit.SECONDS)) t.screen.destroyForcibly(); long ms = SystemClock.uptimeMillis() - t.begun; t.over = true; t.ear.join(5000);
            org.json.JSONObject r = new org.json.JSONObject().put("ms", t.join(ms)).put("file", FILE).put("peak", t.peak / 32768.0).put("covered", t.covered); if (t.silent != null) r.put("no_sound", t.silent); return r;
        } finally { t.over = true; new File(PART).delete(); }
    }

    /** Everything that plays, as AAC, with the time at which each piece was heard. */
    private void hear() {
        AudioRecord r = null; MediaCodec c = null; AudioManager a = null; int music = AudioManager.STREAM_MUSIC, was = -1;
        try {
            AudioFormat f = new AudioFormat.Builder().setSampleRate(RATE).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build();
            r = new AudioRecord.Builder().setContext(Ear.context()).setAudioSource(MediaRecorder.AudioSource.REMOTE_SUBMIX).setBufferSizeInBytes(RATE * 4).setAudioFormat(f).build(); r.startRecording(); if (r.getRecordingState() != AudioRecord.RECORDSTATE_RECORDING) throw new IllegalStateException("it did not start");
            a = (AudioManager) Ear.context().getSystemService(android.content.Context.AUDIO_SERVICE); 
            MediaFormat m = MediaFormat.createAudioFormat("audio/mp4a-latm", RATE, 2); m.setInteger(MediaFormat.KEY_BIT_RATE, 160000); m.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC); m.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 1 << 14);
            c = MediaCodec.createEncoderByType("audio/mp4a-latm"); c.configure(m, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE); c.start(); heard = true;
            short[] b = new short[2048]; long n = 0; MediaCodec.BufferInfo i = new MediaCodec.BufferInfo(); AudioTimestamp t = new AudioTimestamp();
            while (!over) {
                int got = 0; while (got < b.length) { int k = r.read(b, got, b.length - got); if (k <= 0) throw new IllegalStateException("it broke off (" + k + ")"); got += k; }
                if (first == Long.MIN_VALUE && r.getTimestamp(t, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) first = t.nanoTime / 1000 - t.framePosition * 1_000_000 / RATE;
                // Once Android has turned to the recording, the volume is that of the recording alone. Before that it would be the speaker's.
                if (a != null && was < 0 && (a.getDevicesForStream(music) & AudioSystem.DEVICE_OUT_REMOTE_SUBMIX) != 0) { was = a.getStreamVolume(music); a.setStreamVolume(music, a.getStreamMaxVolume(music), 0); }
                for (short s : b) peak = Math.max(peak, Math.abs((int) s));
                int k = c.dequeueInputBuffer(200000); if (k < 0) throw new IllegalStateException("the encoder does not keep up"); ByteBuffer in = c.getInputBuffer(k); in.clear(); in.order(ByteOrder.nativeOrder()).asShortBuffer().put(b); c.queueInputBuffer(k, 0, b.length * 2, n * 1_000_000 / RATE, 0); n += b.length / 2; drain(c, i, 0);
            }
            if (first == Long.MIN_VALUE) first = SystemClock.uptimeMillis() * 1000 - n * 1_000_000 / RATE; drain(c, i, 50000);
        } catch (Exception e) { silent = "Android does not let its sound be recorded: " + e.getMessage(); System.err.println("no sound on the tape: " + e); }
        finally { try { if (was >= 0) a.setStreamVolume(music, was, 0); } catch (RuntimeException e) { System.err.println("volume: " + e); } if (c != null) c.release(); if (r != null) r.release(); heard = true; }
    }
    private void drain(MediaCodec c, MediaCodec.BufferInfo i, long wait) {
        for (int o; (o = c.dequeueOutputBuffer(i, wait)) >= 0 || o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED; ) {
            if (o < 0) { format = c.getOutputFormat(); continue; }
            if (i.size > 0 && (i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) { Bit x = new Bit(); x.b = new byte[i.size]; c.getOutputBuffer(o).position(i.offset); c.getOutputBuffer(o).get(x.b); x.us = i.presentationTimeUs; sound.add(x); } c.releaseOutputBuffer(o, false);
        }
    }
    /** When the first picture was on the screen, in microseconds since the start: Android's recorder writes that for each one into the file. */
    static long begin(byte[] file, long now, long slept) {
        byte[] one = "#VV1NSC0PET1ME!#".getBytes(), two = "#VV1NSC0PET1ME2#".getBytes(); long at = -1;
        for (int i = file.length - 32; i >= 0 && at < 0; i--) { if (file[i] != '#' || file[i + 1] != 'V') continue; ByteBuffer b = ByteBuffer.wrap(file).order(ByteOrder.LITTLE_ENDIAN); if (same(file, i, one) && b.getInt(i + 16) > 0) at = b.getLong(i + 20); else if (same(file, i, two) && i + 40 <= file.length && b.getInt(i + 28) > 0) at = b.getLong(i + 32) / 1000 - slept; }
        return at > 0 && at <= now && now - at < 1_000_000L * (MOST + 60) ? at : -1;
    }
    private static boolean same(byte[] f, int at, byte[] m) { for (int k = 0; k < m.length; k++) if (f[at + k] != m[k]) return false; return true; }
    /** Picture and sound in one file. How long it is. */
    private long join(long ms) throws Exception {
        MediaExtractor x = new MediaExtractor(); MediaMuxer m = null;
        try {
            byte[] raw = java.nio.file.Files.readAllBytes(new File(PART).toPath()); if (raw.length == 0) throw new Driver.Refused("no_recording", "Android recorded nothing"); long up = SystemClock.uptimeMillis() * 1000; long at = begin(raw, up, SystemClock.elapsedRealtimeNanos() / 1000 - up); if (at < 0) at = up - ms * 1000;
            x.setDataSource(PART); MediaFormat f = Mic.track(x, "video/"); if (f == null) throw new Driver.Refused("no_recording", "Android recorded no picture");
            m = new MediaMuxer(FILE, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4); int v = m.addTrack(f), s = silent == null && format != null && !sound.isEmpty() ? m.addTrack(format) : -1; if (s < 0 && silent == null) silent = "Android gave no sound"; m.start();
            ByteBuffer b = ByteBuffer.allocate(8 << 20); MediaCodec.BufferInfo i = new MediaCodec.BufferInfo(); long last = 0, end = begun * 1000 + ms * 1000 - at, zero = x.getSampleTime(); int k = 0;
            while (true) {
                int n = x.readSampleData(b, 0); long t = n < 0 ? Long.MAX_VALUE : x.getSampleTime() - zero;
                for (; s >= 0 && k < sound.size(); k++) { long u = sound.get(k).us + first - at; if (u > t) break; if (u < 0 || u > Math.max(end, last)) continue; i.set(0, sound.get(k).b.length, u, MediaCodec.BUFFER_FLAG_KEY_FRAME); m.writeSampleData(s, ByteBuffer.wrap(sound.get(k).b), i); }
                if (n < 0) break; i.set(0, n, t, (x.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0 ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0); m.writeSampleData(v, b, i); last = t; x.advance();
            }
            // The last picture stays until the end; without this it would be over at once.
            end = Math.max(end, last + 33000); i.set(0, 0, end, MediaCodec.BUFFER_FLAG_END_OF_STREAM); m.writeSampleData(v, ByteBuffer.allocate(0), i); m.stop(); return end / 1000;
        } catch (java.io.IOException | IllegalStateException e) { throw new Driver.Refused("no_recording", "the recording could not be written: " + e.getMessage()); }
        finally { x.release(); if (m != null) m.release(); }
    }
}
