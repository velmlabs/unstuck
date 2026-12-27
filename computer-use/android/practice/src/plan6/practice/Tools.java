package plan6.practice;

import android.graphics.*;
import android.view.*;
import android.widget.*;

/** Things that need a steady hand: a slider, wheels for a date, a bar with two handles to trim a video, and long texts to copy. The bar and its handles say nothing about themselves; only the picture and the time next to them do. */
final class Tools {
    static final String[] MONTHS = {"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"};
    final Main m; final long seed; float from = 0, to = 1; final int length = 60; TextView cut;
    Tools(Main m, long seed) { this.m = m; this.seed = seed; }
    String address() { return "Jl. Cihampelas No. " + (160 + seed) + " Blok C-7, RT 03/RW 11, Bandung 40131 (ring twice, green gate)"; }

    void show() {
        ScrollView s = new ScrollView(m); LinearLayout l = m.box(false); s.addView(l); l.addView(m.text("New event", 20, true));
        l.addView(m.text("dewi wrote: We meet at the address below.", 14, false)); l.addView(m.text(address(), 14, false));
        l.addView(m.link("Copy link", () -> { m.getSystemService(android.content.ClipboardManager.class).setPrimaryClip(android.content.ClipData.newPlainText("link", "https://meet.example/ev-" + (7000 + seed) + "xQ")); m.toast("Link copied"); }));
        EditText place = box("Address"), link = box("Link"); l.addView(place); l.addView(link);
        LinearLayout date = m.box(true); NumberPicker d = wheel("Day", 1, 31, 5, null), mo = wheel("Month", 0, 11, 0, MONTHS), y = wheel("Year", 1950, 2030, 2026, null); for (NumberPicker p : new NumberPicker[]{d, mo, y}) date.addView(p, new LinearLayout.LayoutParams(0, m.dp(130), 1)); l.addView(date);
        LinearLayout b = m.box(true); b.addView(m.text("Brightness", 15, false)); SeekBar bright = new SeekBar(m); bright.setMax(100); bright.setProgress(50); b.addView(bright, m.grow()); l.addView(b);
        cut = m.text("", 14, false); l.addView(m.text("Trim video", 15, true)); l.addView(new Bar(), new LinearLayout.LayoutParams(-1, m.dp(56))); l.addView(cut); say();
        Button save = new Button(m); save.setText("Save"); save.setOnClickListener(v -> { m.log("event", place.getText() + "|" + link.getText() + "|" + d.getValue() + " " + MONTHS[mo.getValue()] + " " + y.getValue() + "|" + bright.getProgress() + "|" + Math.round(from * length) + "-" + Math.round(to * length)); m.toast("Saved"); }); l.addView(save); m.show("event", s);
    }
    EditText box(String hint) { EditText e = new EditText(m); e.setHint(hint); return e; }
    NumberPicker wheel(String name, int a, int b, int now, String[] says) { NumberPicker p = new NumberPicker(m); p.setMinValue(a); p.setMaxValue(b); if (says != null) p.setDisplayedValues(says); p.setValue(now); p.setContentDescription(name); return p; }
    void say() { cut.setText(String.format(java.util.Locale.ROOT, "0:%02d to %d:%02d", Math.round(from * length), Math.round(to * length) / 60, Math.round(to * length) % 60)); }

    /** A finger takes the handle that is nearer, if it is near enough. */
    final class Bar extends View {
        final Paint p = new Paint(); int held;
        Bar() { super(m); }
        float x(float v) { return m.dp(20) + v * (getWidth() - m.dp(40)); }
        @Override protected void onDraw(Canvas c) {
            for (int k = 0; k < 12; k++) { p.setColor(k % 2 == 0 ? 0xff88aabb : 0xffaaccdd); c.drawRect(x(k / 12f), m.dp(8), x((k + 1) / 12f), getHeight() - m.dp(8), p); } p.setColor(0xaaffffff); c.drawRect(x(0), 0, x(from), getHeight(), p); c.drawRect(x(to), 0, x(1), getHeight(), p);
            p.setColor(0xffffcc00); for (float v : new float[]{from, to}) c.drawRoundRect(x(v) - m.dp(7), 0, x(v) + m.dp(7), getHeight(), m.dp(5), m.dp(5), p);
        }
        @Override public boolean onTouchEvent(MotionEvent e) {
            float v = Math.max(0, Math.min(1, (e.getX() - m.dp(20)) / (getWidth() - m.dp(40))));
            switch (e.getActionMasked()) { case MotionEvent.ACTION_DOWN: float a = Math.abs(e.getX() - x(from)), b = Math.abs(e.getX() - x(to)); held = Math.min(a, b) > m.dp(24) ? 0 : a <= b ? 1 : 2; getParent().requestDisallowInterceptTouchEvent(held > 0); break;
                case MotionEvent.ACTION_MOVE: if (held == 1) from = Math.min(v, to - 0.02f); if (held == 2) to = Math.max(v, from + 0.02f); say(); invalidate(); break; default: held = 0; } return true;
        }
    }
}
