package plan6.practice;
import android.provider.Settings;
import android.security.keystore.*;
import java.io.File;
import java.nio.file.Files;
import java.security.KeyStore;
import java.util.Arrays;
import javax.crypto.*;
import javax.crypto.spec.GCMParameterSpec;

/** A pretend sign-in, kept the way careful apps do it: the token in a file, locked with a key that only Android's key store has. Shows whether it survived a move to another container. */
class Login {
    static void show(Main m) {
        String what; File f = new File(m.getFilesDir(), "token");
        try {
            KeyStore k = KeyStore.getInstance("AndroidKeyStore"); k.load(null); Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
            if (!f.exists()) {
                KeyGenerator g = KeyGenerator.getInstance("AES", "AndroidKeyStore");
                g.init(new KeyGenParameterSpec.Builder("login", KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT).setBlockModes("GCM").setEncryptionPaddings("NoPadding").build());
                c.init(Cipher.ENCRYPT_MODE, g.generateKey()); byte[] t = c.doFinal("ana".getBytes()), iv = c.getIV(), all = Arrays.copyOf(iv, 12 + t.length); System.arraycopy(t, 0, all, 12, t.length); Files.write(f.toPath(), all); what = "signed in now";
            } else {
                byte[] b = Files.readAllBytes(f.toPath()); c.init(Cipher.DECRYPT_MODE, k.getKey("login", null), new GCMParameterSpec(128, b, 0, 12)); what = "still signed in as " + new String(c.doFinal(b, 12, b.length - 12));
            }
        } catch (Exception e) { what = "signed out: " + e; }
        m.log("login", what + ", device " + Settings.Secure.getString(m.getContentResolver(), Settings.Secure.ANDROID_ID)); android.widget.TextView v = new android.widget.TextView(m); v.setText(what); m.root.addView(v);
    }
}
