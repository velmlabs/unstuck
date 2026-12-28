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
        cut = m.text("", 14, false); TextView trim = m.text("Trim video", 15, true); l.addView(trim); l.addView(new Bar(), new LinearLayout.LayoutParams(-1, m.dp(56))); l.addView(cut); say();
        Button save = new Button(m); save.setText("Save"); save.setOnClickListener(v -> { m.log("event", place.getText() + "|" + link.getText() + "|" + d.getValue() + " " + MONTHS[mo.getValue()] + " " + y.getValue() + "|" + bright.getProgress() + "|" + Math.round(from * length) + "-" + Math.round(to * length)); m.toast("Saved"); }); l.addView(save);
        // A longer text with a draft in it, and buttons that add what was copied without saying so.
        EditText note = box("Note"); note.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE); note.setText(DRAFT); LinearLayout adds = m.box(true); l.addView(adds); l.addView(note);
        adds.addView(m.link("Append", () -> note.append(copied()))); adds.addView(m.link("Amid", () -> note.getText().insert(5, copied()))); adds.addView(m.link("Swap", () -> note.getText().replace(5, 8, copied()))); adds.addView(m.link("Mix", () -> note.append(copied() + " and my own words"))); adds.addView(m.link("Later", () -> note.postDelayed(() -> note.append(copied() + " and my own words"), 4000)));
        LinearLayout more = m.box(true); l.addView(more, l.indexOfChild(note)); more.addView(m.link("Neat", () -> note.getText().replace(5, 8, copied().replaceAll("\"([^\"]*)\"", "\u201c$1\u201d").replaceAll("(\\d)(\\d{3})(\\d{3})", "$1,$2,$3")))); more.addView(m.link("Blend", () -> note.getText().replace(5, 8, copied() + " and my own words")));
        // As apps that keep one space between words: with the next longer part that is deleted a space goes too.
        more.addView(m.link("Tidy", () -> { note.addTextChangedListener(new android.text.TextWatcher() {
            int at = -1; public void beforeTextChanged(CharSequence t, int a, int b, int c) { } public void onTextChanged(CharSequence t, int a, int b, int c) { if (b > 4 && c == 0 && a > 0) at = a; }
            public void afterTextChanged(android.text.Editable e) { if (at > 0) { int k = at; at = -1; note.removeTextChangedListener(this); e.delete(k - 1, k); } }
        }); note.getText().insert(5, copied()); }));
        // As a person who changes a sign while what came is taken out.
        more.addView(m.link("Hand", () -> { note.addTextChangedListener(new android.text.TextWatcher() {
            boolean go; public void beforeTextChanged(CharSequence t, int a, int b, int c) { } public void onTextChanged(CharSequence t, int a, int b, int c) { go = b > 4 && c == 0; }
            public void afterTextChanged(android.text.Editable e) { if (go) { note.removeTextChangedListener(this); int k = e.toString().indexOf('.'); e.replace(k, k + 1, "!"); } }
        }); note.getText().insert(5, copied()); }));
        // It stands outside of the text boxes then.
        more.addView(m.link("Say", () -> trim.setText(copied())));
        // Something harmless takes its place, and a button.
        more.addView(m.link("Turn", () -> { trim.setText(copied()); trim.postDelayed(() -> { trim.setText("Clock 40"); LinearLayout w = m.box(true); w.addView(m.link("Swap Paul", () -> m.toast("Swapped"))); l.addView(w, l.indexOfChild(trim) + 1); }, 5000); })); m.show("event", s);
    }
    static final String DRAFT = "Dear Ana,\nthanks for the beans.\n";
    String copied() { return String.valueOf(m.getSystemService(android.content.ClipboardManager.class).getPrimaryClip().getItemAt(0).getText()); }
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
