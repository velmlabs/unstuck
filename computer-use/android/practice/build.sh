#!/bin/bash
# Builds bin/practice.apk, the pretend photo app. Needs a JDK (11+) and x86-64 Linux. Run driver/build.sh first: it shares two files.
set -euo pipefail
cd "$(dirname "$0")"; mkdir -p lib bin; unset JAVA_TOOL_OPTIONS; G=https://dl.google.com/android/maven2/com/android/tools/build
get() { [ -f "lib/$1" ] || curl -fsSL --retry 6 -o "lib/$1" "$3"; echo "$2  lib/$1" | sha256sum -c --quiet || { echo "lib/$1 has the wrong checksum; delete it and try again" >&2; exit 1; }; }
get aapt2.jar 839609d6d776d6dd60a02aa577d97193ce3e650cf1deaabf062321e23bbd6bf6 $G/aapt2/8.13.2-14304508/aapt2-8.13.2-14304508-linux.jar
get apksig.jar c070ed1394629d74641aa0906f60b2ffa1ee77e6366a1f93437f59717b1aeb89 $G/apksig/8.13.2/apksig-8.13.2.jar
[ -x lib/aapt2 ] || (cd lib && jar xf aapt2.jar aapt2 && chmod +x aapt2)
[ -f lib/practice.p12 ] || keytool -genkeypair -keystore lib/practice.p12 -storetype PKCS12 -storepass practice -alias k -keyalg RSA -keysize 2048 -validity 9999 -dname CN=practice 2>/dev/null
L=../driver/lib; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; mkdir "$T/c"
lib/aapt2 link -I $L/android.jar --manifest AndroidManifest.xml -o "$T/a.apk"
javac -nowarn -Xlint:-options --release 11 -cp $L/android.jar -d "$T/c" src/plan6/practice/*.java 2>&1 | { grep -v -e '^Note' -e '^Picked' || true; }
find "$T/c" -name '*.class' -print0 | xargs -0 java -cp $L/r8.jar com.android.tools.r8.D8 --min-api 26 --lib $L/android.jar --output "$T" 2>&1 | grep -iE '^error|failed' && exit 1
(cd "$T" && jar uf a.apk classes.dex)
java -cp lib/apksig.jar Sign.java lib/practice.p12 "$T/a.apk" bin/practice.apk 2>&1 | grep -v '^Picked' || true
ls -l bin/practice.apk | awk '{print $NF, $5, "bytes"}'
