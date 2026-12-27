package plan6;

import android.graphics.*;
import android.media.*;
import android.os.*;
import java.io.*;
import java.nio.*;
import java.nio.channels.FileChannel;
import java.util.*;

/** The phone's camera. A phone of ours has none, so it gets Android's virtual one, and what it sees is a file: see android/runtime/config/camera.c. */
final class Camera {
    static final String HELPER = "/system/lib64/plan6-camera.so", FRAME = "/data/local/tmp/plan6-camera", SERVICE = "virtual_camera", NAME = "android.companion.virtualcamera.";
    /** As the camera is built in, lying on its side. Upright pictures are turned for it. */
    static final int W = 1920, H = 1080; private static final int[][] SIZES = {{1920, 1080}, {1280, 720}, {1440, 1080}, {640, 480}};
    private static final Binder[] tokens = new Binder[2], calls = new Binder[2]; private static String film; private static Thread playing; private static volatile boolean stop;

    static boolean there() { return new File(HELPER).exists(); }
    /** Puts one camera on the back and one on the front. They stay as long as this program runs. */
    static synchronized void start() {
        if (!there() || tokens[0] != null) return; new File(FRAME).delete();
        try {
            IBinder s = ServiceManager.checkService(SERVICE); if (s == null) { Driver.run("start", SERVICE); for (int i = 0; i < 50 && s == null; i++) { SystemClock.sleep(100); s = ServiceManager.checkService(SERVICE); } } if (s == null) throw new IOException("Android's virtual camera did not start");
            for (int k = 0; k < 2; k++) { Binder token = new Binder(), call = new Feed(); call.attachInterface(null, NAME + "IVirtualCameraCallback");
                Parcel d = Parcel.obtain(), r = Parcel.obtain();
                try {
                    d.writeInterfaceToken(NAME + "IVirtualCameraService"); d.writeStrongBinder(token); d.writeInt(1); int at = open(d); d.writeInt(SIZES.length); for (int[] z : SIZES) { d.writeInt(1); int a = open(d); d.writeInt(z[0]); d.writeInt(z[1]); d.writeInt(0x23); d.writeInt(30); shut(d, a); }
                    d.writeStrongBinder(call); d.writeInt(90); d.writeInt(1 - k); shut(d, at); d.writeInt(0); s.transact(IBinder.FIRST_CALL_TRANSACTION, d, r, 0); r.readException(); if (r.readInt() == 0) throw new IOException("Android refused the camera");
                } finally { d.recycle(); r.recycle(); }
                calls[k] = call; tokens[k] = token; }
        } catch (Throwable e) { System.err.println("no camera: " + e); tokens[0] = null; }
    }
    /** Tells us when an app looks through the camera and when no longer. Meanwhile Android waits for pictures of ours, so it gets empty ones: what the camera really sees comes from the file. Which call is which differs between the versions, but not what is in them. */
    private static final class Feed extends Binder {
        private final Map<Integer, ImageWriter> streams = new HashMap<>();
        @Override protected synchronized boolean onTransact(int code, Parcel d, Parcel r, int f) throws RemoteException {
            if (code == INTERFACE_TRANSACTION) return super.onTransact(code, d, r, f); if (code > LAST_CALL_TRANSACTION) return true; d.enforceInterface(NAME + "IVirtualCameraCallback"); if (d.dataAvail() < 4) return true; int stream = d.readInt(), more = d.dataAvail();
            if (more > 0 && more <= 60) return true; // it wants one picture; they come anyway
            ImageWriter old = streams.remove(stream); if (old != null) old.close(); if (more == 0 || d.readInt() == 0) return true;
            ImageWriter w = new ImageWriter.Builder(android.view.Surface.CREATOR.createFromParcel(d)).setWidthAndHeight(16, 16).setImageFormat(PixelFormat.RGBA_8888).setMaxImages(4).build(); streams.put(stream, w);
            // Steadily, not once for each that is asked for: Android 15 misses one that comes before it waits, and then waits for three seconds.
            Thread t = new Thread(() -> { try { while (true) { w.queueInputImage(w.dequeueInputImage()); SystemClock.sleep(33); } } catch (RuntimeException e) { /* the camera is closed */ } }, "feed"); t.setDaemon(true); t.start(); return true;
        }
    }
    /** A block that says how long it is. */
    private static int open(Parcel p) { int a = p.dataPosition(); p.writeInt(0); return a; }
    private static void shut(Parcel p, int a) { int e = p.dataPosition(); p.setDataPosition(a); p.writeInt(e - a); p.setDataPosition(e); }

    /** From now on the camera sees this picture, or the beginning of this video. Null: nothing. Says how long the video is, in milliseconds. */
    static synchronized long show(String file) throws Exception {
        if (!there()) throw new Driver.Refused("no_camera", "this phone has no camera that can be shown something. That needs our own phone with Android 15 or later, started anew after the update"); start(); if (tokens[0] == null) throw new Driver.Refused("no_camera", "the camera did not start"); halt(); film = null;
        if (file == null) { new File(FRAME).delete(); return 0; }
        Bitmap b = BitmapFactory.decodeFile(file); if (b != null) { still(b); return 0; }
        still(Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)); stop = false;
        try { long ms = roll(file, true); film = file; return ms; } catch (IOException | RuntimeException e) { System.err.println("not shown: " + e); throw new Driver.Refused("bad_file", "this is no picture and no video that Android can open"); }
    }
    static synchronized String film() { return film; }
    static void clear() { halt(); new File(FRAME).delete(); }

    private static void still(Bitmap b) throws IOException {
        Bitmap o = Bitmap.createBitmap(W, H, Bitmap.Config.ARGB_8888); Canvas c = new Canvas(o); c.drawColor(Color.BLACK); float k = Math.min((float) H / b.getWidth(), (float) W / b.getHeight()); Matrix m = new Matrix(); m.postTranslate(-b.getWidth() / 2f, -b.getHeight() / 2f); m.postScale(k, k); m.postRotate(-90); m.postTranslate(W / 2f, H / 2f);
        c.drawBitmap(b, m, new Paint(Paint.FILTER_BITMAP_FLAG | Paint.ANTI_ALIAS_FLAG)); int[] p = new int[W * H]; o.getPixels(p, 0, W, 0, 0, W, H); byte[] y = new byte[W * H * 3 / 2]; int u = W * H, v = u + u / 4;
        for (int j = 0, i = 0; j < H; j++) for (int x = 0; x < W; x++, i++) { int r = p[i] >> 16 & 255, g = p[i] >> 8 & 255, l = p[i] & 255; y[i] = (byte) ((77 * r + 150 * g + 29 * l + 128) >> 8); if ((j & 1) == 0 && (x & 1) == 0) { y[u++] = (byte) Math.min(255, ((-43 * r - 85 * g + 128 * l + 128) >> 8) + 128); y[v++] = (byte) Math.min(255, ((128 * r - 107 * g - 21 * l + 128) >> 8) + 128); } }
        File t = new File(FRAME + ".new"); try (FileOutputStream f = new FileOutputStream(t)) { f.write(ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN).put(new byte[]{'P', '6', 'C', 'M'}).putInt(W).putInt(H).putInt(0).array()); f.write(y); } t.setReadable(true, false); if (!t.renameTo(new File(FRAME))) throw new IOException("the picture could not be put in place");
    }
    /** Lets the video run once, from the start. Its last picture stays. */
    static synchronized void play() { halt(); String f = film; if (f == null) return; stop = false; playing = new Thread(() -> { try { roll(f, false); } catch (Throwable e) { System.err.println("the video stopped: " + e); } }, "film"); playing.start(); }
    static boolean rolling() { Thread t = playing; return t != null && t.isAlive(); }
    private static void halt() { Thread t = playing; playing = null; if (t == null) return; stop = true; try { t.join(3000); } catch (InterruptedException e) { } }
    /** Only its first picture, or all of it as fast as it was filmed. Says how long it is, in milliseconds. */
    private static long roll(String file, boolean first) throws Exception {
        MediaExtractor x = new MediaExtractor(); MediaCodec c = null;
        try (RandomAccessFile f = new RandomAccessFile(FRAME, "rw")) {
            ByteBuffer map = f.getChannel().map(FileChannel.MapMode.READ_WRITE, 16, W * H * 3 / 2); x.setDataSource(file); MediaFormat m = Mic.track(x, "video/"); if (m == null) throw new IOException("no video"); long ms = m.containsKey(MediaFormat.KEY_DURATION) ? m.getLong(MediaFormat.KEY_DURATION) / 1000 : 0, limit = SystemClock.uptimeMillis() + 10000; int turn = m.containsKey(MediaFormat.KEY_ROTATION) ? m.getInteger(MediaFormat.KEY_ROTATION) : 0; m.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible);
            c = MediaCodec.createDecoderByType(m.getString(MediaFormat.KEY_MIME)); c.configure(m, null, null, 0); c.start(); MediaCodec.BufferInfo i = new MediaCodec.BufferInfo(); boolean end = false; long begin = 0; byte[] out = new byte[W * H * 3 / 2];
            while (!stop) {
                if (!end) end = Mic.give(x, c); int o = c.dequeueOutputBuffer(i, 10000); if (first && SystemClock.uptimeMillis() > limit) throw new IOException("no picture"); if (o < 0) continue; if (begin == 0) begin = SystemClock.uptimeMillis(); long wait = begin + i.presentationTimeUs / 1000 - SystemClock.uptimeMillis(); if (wait > 0) SystemClock.sleep(Math.min(wait, 1000));
                if (i.size > 0 && wait > -100) try (Image p = c.getOutputImage(o)) { if (p != null) { turned(p, turn, out); map.position(0); map.put(out); if (first) return ms; } } c.releaseOutputBuffer(o, false); if ((i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) return ms; // one that comes too late is left out
            }
            return ms;
        } finally { if (c != null) c.release(); x.release(); }
    }
    /** Fits a picture of the video into the camera's, turned as `still` does. Videos leave out the darkest and brightest values. */
    private static void turned(Image p, int turn, byte[] out) {
        Rect r = p.getCropRect(); int t = ((turn - 90) % 360 + 360) % 360, at = 0; boolean side = t % 180 == 90;
        for (int k = 0; k < 3; k++) {
            Image.Plane l = p.getPlanes()[k]; ByteBuffer b = l.getBuffer(); int d = k == 0 ? 1 : 2, sw = r.width() / d, sh = r.height() / d, w = W / d, h = H / d, row = l.getRowStride(), px = l.getPixelStride(), base = r.top / d * row + r.left / d * px; byte[] s = new byte[b.remaining()]; b.get(s);
            float z = Math.max((side ? sh : sw) / (float) w, (side ? sw : sh) / (float) h); int fit = Math.round((side ? sh : sw) / z), fith = Math.round((side ? sw : sh) / z), x0 = (w - fit) / 2, y0 = (h - fith) / 2; int[] ux = new int[w], uy = new int[h]; for (int x = 0; x < w; x++) ux[x] = x < x0 || x >= x0 + fit ? -1 : Math.min((int) ((x - x0) * z), (side ? sh : sw) - 1); for (int y = 0; y < h; y++) uy[y] = y < y0 || y >= y0 + fith ? -1 : Math.min((int) ((y - y0) * z), (side ? sw : sh) - 1);
            byte[] full = new byte[256]; for (int v = 0; v < 256; v++) full[v] = (byte) Math.max(0, Math.min(255, k == 0 ? (v - 16) * 255 / 219 : (v - 128) * 255 / 224 + 128));
            for (int y = 0; y < h; y++) for (int x = 0; x < w; x++, at++) { int a = ux[x], c = uy[y]; if (a < 0 || c < 0) { out[at] = (byte) (k == 0 ? 0 : 128); continue; }
                int sx = t == 0 ? a : t == 180 ? sw - 1 - a : t == 90 ? c : sw - 1 - c, sy = t == 0 ? c : t == 180 ? sh - 1 - c : t == 90 ? sh - 1 - a : a; out[at] = full[s[base + sy * row + sx * px] & 255]; }
        }
    }
}
