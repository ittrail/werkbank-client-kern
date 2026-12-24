#!/bin/bash
# Baut den Kern für den Mac, erzeugt die Kotlin-Bindung (ohne die Android-Eigenheiten) und lässt probe/Main.kt in einer JVM dagegen laufen
set -euo pipefail
cd "$(dirname "$0")/.."
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@21} PATH="${JAVA_HOME:-/opt/homebrew/opt/openjdk@21}/bin:$PATH"
out=target/probe-kotlin; rm -rf "$out"; mkdir -p "$out" target/jars
[ -s target/gegenseite.mjs ] || node pruefung/bauen.mjs
cargo build --release -q -p werkbank-kern --lib
cargo run --release -q -p bindgen --bin uniffi-bindgen -- generate target/release/libwerkbank_kern.dylib --language kotlin --no-format --out-dir "$out/src"
# In einer gewöhnlichen JVM gibt es den Aufräumer von Android nicht
sed -i '' -e 's/android\.system\.SystemCleaner\.cleaner()/java.lang.ref.Cleaner.create()/' -e 's/if (Build\.VERSION.*{/if (true) {/' -e '/^import android/d' -e '/RequiresApi/d' "$out"/src/at/ittrail/werkbank/kern/*.kt
jar() { local f="target/jars/$(basename "$1")"; [ -s "$f" ] || curl -fsSL -o "$f" "https://repo.maven.apache.org/maven2/$1"; echo "$f"; }
cp_all="$(jar net/java/dev/jna/jna/5.19.1/jna-5.19.1.jar):$(jar org/jetbrains/kotlinx/kotlinx-coroutines-core-jvm/1.11.0/kotlinx-coroutines-core-jvm-1.11.0.jar)"
kotlinc -nowarn -cp "$cp_all" -include-runtime -d "$out/probe.jar" $(find "$out/src" -name '*.kt') probe/Main.kt
java -Xms96m -Xmx96m -XX:+AlwaysPreTouch --enable-native-access=ALL-UNNAMED -Djna.library.path=target/release -cp "$out/probe.jar:$cp_all" MainKt
