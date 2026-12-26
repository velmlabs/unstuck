package plan6.practice;

import java.util.Random;

/** Four short pieces of music, made here so that nobody else's is needed. */
final class Songs {
    static final int RATE = 22050, SECONDS = 24;
    static final String[] KINDS = {"calm", "metal", "dance", "arcade"};
    static double hz(int note) { return 440 * Math.pow(2, (note - 69) / 12.0); }

    static short[] make(String kind) {
        double[] o = new double[RATE * SECONDS]; Random r = new Random(5);
        switch (kind) {
            case "calm": { // a plucked guitar over a soft pad, 72 beats a minute
                int[][] c = {{48, 55, 60, 64, 67, 71}, {45, 52, 57, 60, 64, 67}, {41, 48, 53, 57, 60, 64}, {43, 50, 55, 59, 62, 64}}; int[] order = {0, 2, 3, 4, 5, 4, 3, 2}; double eighth = 60 / 72.0 / 2;
                for (int k = 0; k * eighth < SECONDS; k++) { int[] h = c[k / 8 % 4]; pluck(o, k * eighth, hz(h[order[k % 8]]), k % 8 == 0 ? 0.32 : 0.2, r); if (k % 8 == 0) for (int n = 1; n < 5; n++) pad(o, k * eighth, 8 * eighth, hz(h[n]), 0.035); }
                break; }
            case "metal": { // distorted fifths and double bass, 176 beats a minute
                int[] riff = {40, 40, 40, 43, 40, 40, 46, 45}; double s = 60 / 176.0 / 2;
                for (int k = 0; k * s < SECONDS; k++) { for (int n : new int[]{0, 7, 12}) saw(o, k * s, s * 0.95, hz(riff[k / 2 % 8] + n), 0.5); }
                for (int i = 0; i < o.length; i++) o[i] = Math.tanh(o[i] * 6) * 0.45;
                for (int k = 0; k * s < SECONDS; k++) { kick(o, k * s, 0.5); if (k % 4 == 2) noise(o, k * s, 0.12, 0.55, r); noise(o, k * s, 0.03, 0.2, r); }
                break; }
            case "dance": { // four to the floor, 128 beats a minute
                double b = 60 / 128.0; int[] bass = {45, 45, 41, 43};
                for (int k = 0; k * b < SECONDS; k++) { kick(o, k * b, 0.8); noise(o, (k + 0.5) * b, 0.05, 0.25, r); if (k % 2 == 1) noise(o, k * b, 0.1, 0.3, r); int n = bass[k / 8 % 4]; for (int q = 1; q < 4; q++) saw(o, (k + q / 4.0) * b, b / 5, hz(n - 12), 0.22); for (int t : new int[]{0, 3, 7, 12}) saw(o, (k + 0.5) * b, b / 4, hz(n + 12 + t), 0.07); }
                break; }
            default: { // a quick game tune from square waves
                int[] t = {76, 79, 84, 79, 76, 72, 74, 76, 77, 81, 86, 81, 77, 74, 76, 77}; double s = 60 / 150.0 / 2;
                for (int k = 0; k * s < SECONDS; k++) { square(o, k * s, s * 0.8, hz(t[k % 16]), 0.22); square(o, k * s, s * 0.5, hz(t[k / 8 * 8 % 16] - 24), 0.16); if (k % 2 == 1) noise(o, k * s, 0.03, 0.15, r); } }
        }
        short[] out = new short[o.length]; for (int i = 0; i < out.length; i++) out[i] = (short) (Math.tanh(o[i]) * 30000); return out;
    }
    interface Wave { double at(double t); }
    private static void add(double[] o, double from, double sec, Wave w) { int a = (int) (from * RATE), n = (int) (sec * RATE); for (int i = 0; i < n && a + i < o.length; i++) o[a + i] += w.at(i / (double) RATE) * Math.min(1, Math.min(i, n - i) / 60.0); }
    private static void saw(double[] o, double from, double sec, double f, double v) { add(o, from, sec, t -> v * (2 * (t * f % 1) - 1)); }
    private static void square(double[] o, double from, double sec, double f, double v) { add(o, from, sec, t -> t * f % 1 < 0.5 ? v : -v); }
    private static void kick(double[] o, double from, double v) { add(o, from, 0.22, t -> v * Math.sin(2 * Math.PI * (50 * t + 5 * (1 - Math.exp(-t * 35)))) * Math.exp(-t * 14)); }
    private static void noise(double[] o, double from, double sec, double v, Random r) { add(o, from, sec, t -> v * (r.nextDouble() * 2 - 1) * Math.exp(-t * 3 / sec)); }
    private static void pad(double[] o, double from, double sec, double f, double v) { add(o, from, sec, t -> v * Math.sin(2 * Math.PI * f * t) * Math.sin(Math.PI * t / sec)); }
    /** A string: noise that goes round and round and gets softer. */
    private static void pluck(double[] o, double from, double f, double v, Random r) {
        double[] s = new double[Math.max(2, (int) (RATE / f))]; double last = 0; for (int i = 0; i < s.length; i++) { last = 0.5 * last + 0.5 * (r.nextDouble() * 2 - 1); s[i] = last * 2; }
        int a = (int) (from * RATE); for (int i = 0; i < RATE * 2.5 && a + i < o.length; i++) { int k = i % s.length; double x = s[k]; s[k] = 0.4985 * (s[k] + s[(k + 1) % s.length]); o[a + i] += v * x; }
    }
}
