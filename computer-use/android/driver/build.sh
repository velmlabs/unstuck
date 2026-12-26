#!/bin/bash
# Builds bin/driver.jar, the program that runs on the phone. Needs a JDK (11+). Downloads two build-only files once and checks them.
set -euo pipefail
cd "$(dirname "$0")"; mkdir -p lib bin; unset JAVA_TOOL_OPTIONS
get() { [ -f "lib/$1" ] || curl -fsSL --retry 6 -o "lib/$1" "$3"; echo "$2  lib/$1" | sha256sum -c --quiet || { echo "lib/$1 has the wrong checksum; delete it and try again" >&2; exit 1; }; }
get r8.jar 1b6a1ae2e088c7821256c71e1e5df7b0d0b1e4ed397bede779bfe116754895ac https://dl.google.com/android/maven2/com/android/tools/r8/9.6.3/r8-9.6.3.jar
get android.jar 6e67dca81d30295e31ee6a28cfb601b6b66aaeaee51a92386ed099a64cea5996 https://repo1.maven.org/maven2/org/robolectric/android-all/13-robolectric-9030017/android-all-13-robolectric-9030017.jar
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
javac -nowarn -Xlint:-options --release 11 -cp lib/android.jar -d "$T" src/plan6/*.java
find "$T" -name '*.class' -print0 | xargs -0 java -cp lib/r8.jar com.android.tools.r8.D8 --min-api 30 --lib lib/android.jar --output bin/driver.jar 2>&1 | grep -iE '^error|failed' && exit 1
ls -l bin/driver.jar | awk '{print $NF, $5, "bytes"}'
