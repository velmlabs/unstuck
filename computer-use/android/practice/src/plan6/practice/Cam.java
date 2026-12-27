package plan6.practice;

import android.graphics.*;
import android.hardware.camera2.*;
import android.media.*;
import android.os.*;
import android.util.Size;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.*;

/** The app's own camera, with a preview, a shutter for photos and one for videos. What it takes goes to files/taken.jpg or files/taken.mp4. */
final class Cam {
    final Main m; final HandlerThread t = new HandlerThread("cam"); final Handler h; final TextureView view; CameraDevice device; ImageReader still; MediaRecorder film; Surface preview; int turn; Size size; boolean front; TextView clock, video; long since;
    Cam(Main m) {
        this.m = m; t.start(); h = new Handler(t.getLooper()); view = new TextureView(m); FrameLayout page = new FrameLayout(m); page.setBackgroundColor(Color.BLACK); page.addView(view, new FrameLayout.LayoutParams(-1, m.dp(480)));
        LinearLayout top = m.box(true); top.setBackgroundColor(0xffffffff); top.addView(m.icon("⬅️", "Back", () -> { close(); m.gallery(); })); top.addView(m.text("Camera", 19, true), m.grow()); clock = m.text("", 16, true); top.addView(clock); page.addView(top, new FrameLayout.LayoutParams(-1, -2));
        LinearLayout low = m.box(true); low.setBackgroundColor(0xffffffff); video = m.link("Record video", this::record); video.setGravity(Gravity.CENTER); low.addView(video, m.grow()); low.addView(m.icon("⚪", "Take photo", this::shoot), m.grow()); low.addView(m.icon("🔄", "Switch camera", () -> { front = !front; shut(); open(); }), m.grow()); page.addView(low, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));
        m.show("camera", page);
        view.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() { public void onSurfaceTextureAvailable(SurfaceTexture s, int w, int h) { open(); } public void onSurfaceTextureSizeChanged(SurfaceTexture s, int w, int h) { } public boolean onSurfaceTextureDestroyed(SurfaceTexture s) { return true; } public void onSurfaceTextureUpdated(SurfaceTexture s) { frames++; } });
    }
    int frames;
    /** What was taken last. */
    static Bitmap look(Main m) {
        File j = new File(m.getFilesDir(), "taken.jpg"), v = new File(m.getFilesDir(), "taken.mp4");
        if (v.exists() && v.lastModified() > j.lastModified()) { MediaMetadataRetriever r = new MediaMetadataRetriever(); try { r.setDataSource(v.getPath()); return r.getFrameAtTime(1000000); } catch (Exception e) { return null; } }
        try { return ImageDecoder.decodeBitmap(ImageDecoder.createSource(j)); } catch (IOException e) { return null; }
    }
    void fail(String what, Exception e) { m.later.post(() -> { m.log("camera_failed", what + ": " + e); m.toast("The camera does not work"); }); }
    void open() {
        try {
            CameraManager c = m.getSystemService(CameraManager.class); String id = null; for (String i : c.getCameraIdList()) if (c.getCameraCharacteristics(i).get(CameraCharacteristics.LENS_FACING) == (front ? 0 : 1)) id = i; if (id == null) throw new IOException("no camera");
            CameraCharacteristics k = c.getCameraCharacteristics(id); turn = k.get(CameraCharacteristics.SENSOR_ORIENTATION); size = new Size(1280, 720); still = ImageReader.newInstance(1920, 1080, ImageFormat.JPEG, 2); still.setOnImageAvailableListener(r -> { try (Image i = r.acquireLatestImage()) { byte[] b = new byte[i.getPlanes()[0].getBuffer().remaining()]; i.getPlanes()[0].getBuffer().get(b); taken("taken.jpg", b); } catch (Exception e) { fail("photo", e); } }, h);
            c.openCamera(id, new CameraDevice.StateCallback() { public void onOpened(CameraDevice d) { device = d; m.log("camera", front ? "front" : "back"); run(false); } public void onDisconnected(CameraDevice d) { d.close(); } public void onError(CameraDevice d, int e) { fail("open", new IOException("error " + e)); } }, h);
        } catch (Exception e) { fail("open", e); }
    }
    CameraCaptureSession session;
    void run(boolean filming) {
        try {
            SurfaceTexture s = view.getSurfaceTexture(); s.setDefaultBufferSize(size.getWidth(), size.getHeight()); preview = new Surface(s); List<Surface> to = new ArrayList<>(List.of(preview)); if (filming) to.add(film.getSurface()); else to.add(still.getSurface()); m.later.post(() -> { Matrix x = new Matrix(); float w = view.getWidth(), g = view.getHeight(), want = w * 16 / 9; x.setScale(1, want / g, w / 2, g / 2); view.setTransform(x); });
            device.createCaptureSession(to, new CameraCaptureSession.StateCallback() { public void onConfigured(CameraCaptureSession c) { session = c; try { CaptureRequest.Builder b = device.createCaptureRequest(filming ? CameraDevice.TEMPLATE_RECORD : CameraDevice.TEMPLATE_PREVIEW); b.addTarget(preview); if (filming) b.addTarget(film.getSurface()); c.setRepeatingRequest(b.build(), null, h); if (filming) { film.start(); m.later.post(() -> { since = SystemClock.uptimeMillis(); video.setText("Stop"); tick(); }); } } catch (Exception e) { fail("preview", e); } } public void onConfigureFailed(CameraCaptureSession c) { fail("session", new IOException("refused")); } }, h);
        } catch (Exception e) { fail("session", e); }
    }
    void shoot() { h.post(() -> { try { CaptureRequest.Builder b = device.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE); b.addTarget(still.getSurface()); b.set(CaptureRequest.JPEG_ORIENTATION, turn); session.capture(b.build(), null, h); } catch (Exception e) { fail("shutter", e); } }); }
    void record() {
        if (since > 0) { since = 0; h.post(() -> { try { film.stop(); film.release(); film = null; taken("taken.mp4", null); } catch (Exception e) { fail("stop", e); } }); return; }
        if (!m.may("RECORD_AUDIO")) { m.requestPermissions(new String[]{"android.permission.RECORD_AUDIO"}, 4); return; }
        h.post(() -> { try { film = new MediaRecorder(m); film.setAudioSource(MediaRecorder.AudioSource.CAMCORDER); film.setVideoSource(MediaRecorder.VideoSource.SURFACE); film.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4); film.setVideoEncoder(MediaRecorder.VideoEncoder.H264); film.setAudioEncoder(MediaRecorder.AudioEncoder.AAC); film.setVideoSize(1280, 720); film.setVideoFrameRate(15); film.setVideoEncodingBitRate(3000000); film.setAudioSamplingRate(44100); film.setAudioEncodingBitRate(96000); film.setOrientationHint(turn); film.setOutputFile(new File(m.getFilesDir(), "taken.mp4").getPath()); film.prepare(); session.close(); run(true); } catch (Exception e) { fail("record", e); } });
    }
    void tick() { if (since == 0) { clock.setText(""); return; } long s = (SystemClock.uptimeMillis() - since) / 1000; clock.setText(String.format(Locale.ROOT, "%d:%02d", s / 60, s % 60)); m.later.postDelayed(this::tick, 500); }
    void taken(String name, byte[] b) throws IOException {
        if (b != null) try (FileOutputStream o = m.openFileOutput(name, 0)) { o.write(b); } int n = frames;
        m.later.post(() -> { m.log("taken", name + " after " + n + " frames"); close(); m.photo = "camera"; m.filters(); });
    }
    void shut() { if (device != null) device.close(); device = null; if (still != null) still.close(); }
    void close() { since = 0; h.post(() -> { shut(); t.quitSafely(); }); }
}
