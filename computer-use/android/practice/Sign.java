import com.android.apksig.*; import java.io.*; import java.security.*; import java.security.cert.*; import java.util.*;
/** Signs an APK with a throwaway key: Sign <keystore> <in> <out> */
class Sign { public static void main(String[] a) throws Exception {
    KeyStore k = KeyStore.getInstance("PKCS12"); try (InputStream i = new FileInputStream(a[0])) { k.load(i, "practice".toCharArray()); }
    ApkSigner.SignerConfig c = new ApkSigner.SignerConfig.Builder("practice", (PrivateKey) k.getKey("k", "practice".toCharArray()), List.of((X509Certificate) k.getCertificate("k"))).build();
    new ApkSigner.Builder(List.of(c)).setInputApk(new File(a[1])).setOutputApk(new File(a[2])).build().sign(); } }
