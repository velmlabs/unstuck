#!/bin/bash
# Checks what is hidden and what is kept of it, on the computer. Run android/driver/build.sh first: it gets lib/android.jar.
set -euo pipefail; cd "$(dirname "$0")/.."; unset JAVA_TOOL_OPTIONS; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
javac -nowarn -Xlint:-options --release 11 -cp lib/android.jar -d "$T" src/plan6/Guard.java test/GuardTest.java; java -cp "$T:lib/android.jar" plan6.GuardTest
