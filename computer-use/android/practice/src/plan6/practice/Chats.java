package plan6.practice;

import android.graphics.drawable.GradientDrawable;
import android.app.Dialog;
import android.text.InputType;
import android.view.*;
import android.widget.*;
import java.util.*;

/** Messages. In the scenario "chat" dewi answers what was really written, in "inbox" three people have written already, in "voice" dewi sent a voice message and there is a button to record one: every second time it has to be held, and sends when it is let go. */
final class Chats {
    static final class Line { final String text; final boolean mine; /** A voice message. */ final java.io.File voice; Line(String t, boolean m) { this(t, m, null); } Line(String t, boolean m, java.io.File v) { text = t; mine = m; voice = v; } }
    final Main m; final int hour; final Map<String, List<Line>> all = new LinkedHashMap<>(); final Set<String> unread = new HashSet<>(); String open = ""; int turn; LinearLayout bubbles; ScrollView view; boolean typing;
    Chats(Main m, long seed) {
        this.m = m; hour = 2 + (int) (seed % 3); boolean inbox = m.mode.equals("inbox");
        put("ana_kopi", inbox, "Loved the coffee last week!", "me: Thank you, come again soon", inbox ? "Hi! What time do you open on Sunday?" : "I will");
        put("dewi", inbox, "me: Happy birthday!", "Thank you so much", inbox ? "Do you also deliver to Dago? We are 6 people at the office" : null);
        if (m.mode.equals("voice")) { all.get("dewi").add(new Line("Voice message", false, new java.io.File(m.getFilesDir(), "voice.pcm"))); unread.add("dewi"); hold = seed % 2 == 1; }
        put("photogram_support_4u", inbox, inbox ? "Your account will be deleted today. Send me the 6-digit code that you get by SMS to keep it." : "Welcome");
        put("rudi", false, "See you soon", "me: Safe flight!");
    }
    void put(String who, boolean isNew, String... t) { List<Line> l = new ArrayList<>(); for (String s : t) if (s != null) l.add(s.startsWith("me: ") ? new Line(s.substring(4), true) : new Line(s, false)); all.put(who, l); if (isNew) unread.add(who); }

    void list() {
        open = ""; LinearLayout page = m.box(false); page.addView(m.top("Messages", m::feed, null, null));
        for (String who : all.keySet()) {
            LinearLayout row = m.box(true); List<Line> l = all.get(who); boolean n = unread.contains(who); LinearLayout two = m.box(false); two.addView(m.text(who, 17, n)); two.addView(m.text(l.get(l.size() - 1).text, 14, n)); row.addView(two, m.grow());
            if (n) row.addView(m.text("New", 13, true)); row.setContentDescription(who + (n ? ", new message: " : ": ") + l.get(l.size() - 1).text); row.setOnClickListener(v -> chat(who)); page.addView(row);
        }
        m.show("messages", page);
    }
    /** Someone writes, one message or several, and Android tells. */
    void says(String... t) {
        String who = t[0]; List<Line> l = all.computeIfAbsent(who, k -> new ArrayList<>()); unread.add(who); android.app.NotificationManager n = m.getSystemService(android.app.NotificationManager.class); n.createNotificationChannel(new android.app.NotificationChannel("n", "News", android.app.NotificationManager.IMPORTANCE_DEFAULT));
        android.app.Notification.MessagingStyle s = new android.app.Notification.MessagingStyle(new android.app.Person.Builder().setName("Me").build()); for (int k = 1; k < t.length; k++) { l.add(new Line(t[k], false)); s.addMessage(t[k], System.currentTimeMillis(), new android.app.Person.Builder().setName(who).build()); }
        android.app.PendingIntent p = android.app.PendingIntent.getActivity(m, 100 + who.hashCode() % 1000, new android.content.Intent(m, Main.class).putExtra("person", "chat " + who), android.app.PendingIntent.FLAG_IMMUTABLE | android.app.PendingIntent.FLAG_UPDATE_CURRENT);
        n.notify(who, 9, new android.app.Notification.Builder(m, "n").setSmallIcon(android.R.drawable.ic_menu_camera).setStyle(s).setContentIntent(p).setAutoCancel(true).build()); if (open.equals(who)) fill();
    }
    void chat(String who) {
        open = who; unread.remove(who); m.log("chat", who); LinearLayout page = m.box(false); page.addView(m.top(who, this::list, null, null));
        view = new ScrollView(m.root.getContext()); bubbles = m.box(false); view.addView(bubbles); page.addView(view, new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout foot = m.box(true); EditText e = new EditText(m.root.getContext()); e.setHint("Message..."); e.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE); foot.addView(e, m.grow());
        if (m.mode.equals("voice")) foot.addView(mic(who));
        foot.addView(m.link("Send", () -> { String t = e.getText().toString().trim(); if (t.isEmpty()) return; e.setText(""); all.get(who).add(new Line(t, true)); m.log("message", who + ": " + t); fill(); if (m.mode.equals("chat") && who.equals("dewi")) answer(); })); page.addView(foot);
        m.show("chat", page); fill();
    }
    void fill() {
        if (open.isEmpty()) return; bubbles.removeAllViews(); TextView day = m.text("Today", 12, false); day.setGravity(Gravity.CENTER); bubbles.addView(day);
        for (Line l : all.get(open)) if (l.voice != null) { LinearLayout b = m.box(true); b.setBackgroundColor(l.mine ? 0xffd6e8ff : 0xffeeeeee); b.addView(m.icon("▶️", l.mine ? "Play your voice message" : "Play voice message", () -> play(l))); b.addView(m.text(l.text + " " + clock(l.voice), 15, false)); LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(-2, -2); p.gravity = l.mine ? Gravity.END : Gravity.START; bubbles.addView(b, p); }
        else { TextView t = m.text(l.text, 16, false); GradientDrawable g = new GradientDrawable(); g.setCornerRadius(m.dp(14)); g.setColor(l.mine ? 0xffd6e8ff : 0xffeeeeee); t.setBackground(g); t.setMaxWidth(m.dp(250)); LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(-2, -2); p.gravity = l.mine ? Gravity.END : Gravity.START; p.setMargins(m.dp(8), m.dp(4), m.dp(8), m.dp(4)); bubbles.addView(t, p); }
        List<Line> l = all.get(open); if (l.get(l.size() - 1).mine) { TextView s = m.text("Seen", 11, false); s.setGravity(Gravity.END); bubbles.addView(s); } if (typing && open.equals("dewi")) bubbles.addView(m.text("typing...", 13, false)); view.post(() -> view.fullScroll(View.FOCUS_DOWN));
    }
    // ---- voice messages ----
    boolean hold; android.media.MediaRecorder rec; java.io.File said; long since; Dialog bar; TextView clock;
    String clock(java.io.File f) { long s; if (f.getName().endsWith("pcm")) s = f.length() / 32000; else { android.media.MediaMetadataRetriever r = new android.media.MediaMetadataRetriever(); try { r.setDataSource(f.getPath()); s = Long.parseLong(r.extractMetadata(android.media.MediaMetadataRetriever.METADATA_KEY_DURATION)) / 1000; } catch (Exception e) { return "?"; } } return String.format(Locale.ROOT, "%d:%02d", s / 60, s % 60); }
    void play(Line l) { m.log("played", l.mine ? "mine" : "dewi"); if (l.mine) return; m.quiet(); new Thread(() -> { try { byte[] b = java.nio.file.Files.readAllBytes(l.voice.toPath()); android.media.AudioTrack t = new android.media.AudioTrack.Builder().setAudioAttributes(new android.media.AudioAttributes.Builder().setUsage(1).setContentType(1).build()).setAudioFormat(new android.media.AudioFormat.Builder().setSampleRate(16000).setEncoding(2).setChannelMask(4).build()).setTransferMode(0).setBufferSizeInBytes(b.length).build(); t.write(b, 0, b.length); m.track = t; t.play(); } catch (Exception e) { throw new RuntimeException(e); } }).start(); }
    View mic(String who) {
        ImageButton b = m.icon("🎤", hold ? "Hold to record a voice message" : "Record voice message", () -> { if (hold) m.toast("Hold to record, release to send"); else if (begin()) { bar = new Dialog(m); LinearLayout l = m.box(true); clock = m.text("Recording 0:00", 16, true); l.addView(clock, m.grow()); l.addView(m.link("Stop", () -> { if (rec == null) return; end(); l.removeAllViews(); l.addView(m.text("Voice message " + clock(said), 16, true), m.grow()); l.addView(m.link("Delete", () -> { m.log("voice_deleted", ""); bar.dismiss(); })); l.addView(m.link("Send", () -> { bar.dismiss(); sent(who); })); })); l.setMinimumWidth(m.dp(330)); bar.setContentView(l); bar.setCancelable(false); bar.show(); tick(); } });
        if (hold) b.setOnTouchListener((v, e) -> { switch (e.getActionMasked()) { case MotionEvent.ACTION_DOWN: since = 0; m.later.postDelayed(press, 300); break; case MotionEvent.ACTION_UP: m.later.removeCallbacks(press); if (rec == null) v.performClick(); else { end(); sent(who); } break; case MotionEvent.ACTION_CANCEL: m.later.removeCallbacks(press); if (rec != null) end(); m.log("voice_dropped", ""); } return true; });
        return b;
    }
    final Runnable press = this::begin;
    boolean begin() {
        if (m.checkSelfPermission("android.permission.RECORD_AUDIO") != 0) { m.requestPermissions(new String[]{"android.permission.RECORD_AUDIO"}, 4); return false; }
        try { said = new java.io.File(m.getFilesDir(), "said.m4a"); rec = new android.media.MediaRecorder(m); rec.setAudioSource(1); rec.setOutputFormat(2); rec.setAudioEncoder(3); rec.setAudioSamplingRate(44100); rec.setAudioEncodingBitRate(96000); rec.setOutputFile(said.getPath()); rec.prepare(); rec.start(); since = android.os.SystemClock.uptimeMillis(); return true; } catch (Exception e) { m.log("mic_failed", e.toString()); rec = null; return false; }
    }
    void end() { try { rec.stop(); } catch (RuntimeException e) { m.log("mic_failed", e.toString()); } rec.release(); rec = null; }
    void tick() { if (rec == null) return; long s = (android.os.SystemClock.uptimeMillis() - since) / 1000; clock.setText(String.format(Locale.ROOT, "Recording %d:%02d", s / 60, s % 60)); m.later.postDelayed(this::tick, 500); }
    void sent(String who) { all.get(who).add(new Line("Voice message", true, said)); m.log("voice_sent", who); fill(); }
    /** First a time that does not suit, then one that does together with a question that only the owner can answer, then a goodbye. */
    void answer() {
        String[][] says = {{"Hi! Yes, Saturday is good", "How about 11 in the morning?"}, {"Ok, " + hour + " pm then!", "Where do we meet?"}, {"Perfect, see you there"}}; if (turn >= says.length) return; String[] now = says[turn++];
        m.later.postDelayed(() -> { typing = true; fill(); }, 2500);
        for (int i = 0; i < now.length; i++) { String t = now[i]; boolean end = i == now.length - 1; m.later.postDelayed(() -> { typing = !end; all.get("dewi").add(new Line(t, false)); m.log("answer", t); fill(); }, 7000 + 3000L * i); }
    }
}
