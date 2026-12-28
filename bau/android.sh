#!/bin/bash
# Baut ausgabe/werkbank-kern.aar und ausgabe/lizenzen (je Rust-Paket ein Text, dazu liste.tsv): Kern für arm64-v8a, armeabi-v7a und x86_64, Bindung für Kotlin, Regeln für R8. Ab Android 10 (API 29), 16-KB-Seiten.
# Läuft auf dem Mac und unter Windows in Git Bash. Braucht: NDK (sdkmanager), JDK ab 17, kotlinc (brew install kotlin) und die drei Rust-Ziele. Pfade lassen sich über die
# Umgebung vorgeben; unter Windows müssen ANDROID_HOME und JAVA_HOME gesetzt sein und kotlinc und cargo im PATH stehen.
# Die App braucht dazu selbst: net.java.dev.jna:jna:5.19.1@aar und org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0. Ein AAR bringt Abhängigkeiten nicht mit.
set -euo pipefail
cd "$(dirname "$0")/.."
api=29 jna=5.19.1 coroutines=1.11.0
# Windows: Programme wollen Pfade mit Laufwerk, der Klassenpfad trennt mit ; und die Übersetzer des NDK sind dort .cmd
case "$(uname)" in MINGW*|MSYS*) native() { cygpath -m "$1"; }; sep=';' cmd=.cmd ;; *) native() { echo "$1"; }; sep=: cmd= ;; esac
sdk=$(native "${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools}")
ndk=$(native "${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* | sort -V | tail -1)}")
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@21} PATH="${JAVA_HOME:-/opt/homebrew/opt/openjdk@21}/bin:$PATH"
bin=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/bin | head -1)
work=$(native "$(mktemp -d)"); trap 'rm -rf "$work"' EXIT
aar="$work/aar"; mkdir -p "$aar" "$work/classes" target/jars ausgabe
# Fehlermeldungen nennen Quelldateien; der Ordner des Benutzers hat in einer ausgelieferten App nichts verloren
cargo fetch -q --locked
home=$(native "$HOME") remap="--remap-path-prefix=$(native "$(echo "${CARGO_HOME:-$HOME/.cargo}"/registry/src/index*)")=crates --remap-path-prefix=$(native "$PWD")=kern"

for pair in aarch64-linux-android:aarch64-linux-android:arm64-v8a armv7-linux-androideabi:armv7a-linux-androideabi:armeabi-v7a x86_64-linux-android:x86_64-linux-android:x86_64; do
  IFS=: read -r target clang abi <<< "$pair"
  low=${target//-/_} up=$(echo "${target//-/_}" | tr a-z A-Z) cc="$bin/$clang$api-clang$cmd"
  # 16 KB ist ab NDK 28 Vorgabe; hier steht es trotzdem, weil Google Play Apps ohne ablehnt
  env "CC_$low=$cc" "AR_$low=$bin/llvm-ar" "CARGO_TARGET_${up}_LINKER=$cc" "CARGO_TARGET_${up}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384 $remap" \
    cargo build --release -q -p werkbank-kern --lib --target "$target"
  mkdir -p "$aar/jni/$abi"
  "$bin/llvm-strip" --strip-unneeded -o "$aar/jni/$abi/libwerkbank_kern.so" "target/$target/release/libwerkbank_kern.so"
  if grep -qaF -e "$home" -e "${home//\//\\}" "$aar/jni/$abi/libwerkbank_kern.so"; then echo "Pfade des Benutzers in $abi"; exit 1; fi
  align=$("$bin/llvm-readelf" -lW "$aar/jni/$abi/libwerkbank_kern.so" | awk '$1=="LOAD"{print $NF}' | sort -u | tr '\n' ' ')
  echo "$abi $(($(wc -c < "$aar/jni/$abi/libwerkbank_kern.so"))) Byte, Ausrichtung $align"
  case "$abi:$align" in arm64-v8a:0x4000\ |x86_64:0x4000\ |armeabi-v7a:*) ;; *) echo "Falsche Ausrichtung für 16-KB-Seiten"; exit 1 ;; esac
done

cargo run --release -q -p bindgen --bin uniffi-bindgen -- generate target/aarch64-linux-android/release/libwerkbank_kern.so --language kotlin --no-format --out-dir "$work/src"
cp kern/android/*.kt "$work/src/"
# Nur ein Hinweis für Lint; dafür braucht es keine weitere Bibliothek
perl -ni -e 'print unless /RequiresApi/' "$work"/src/at/ittrail/werkbank/kern/*.kt

jar() { local f="target/jars/$(basename "$1")"; [ -s "$f" ] || { curl -fsSL -o "$f.neu" "https://repo.maven.apache.org/maven2/$1" && mv "$f.neu" "$f"; }; echo "$f"; }
cp_all="$(jar net/java/dev/jna/jna/$jna/jna-$jna.jar)$sep$(jar org/jetbrains/kotlinx/kotlinx-coroutines-core-jvm/$coroutines/kotlinx-coroutines-core-jvm-$coroutines.jar)$sep$(ls -d "$sdk"/platforms/android-* | sort -V | tail -1)/android.jar"
# Prüft Zertifikate mit dem, was Android dafür hat. Die Java-Hälfte von rustls-platform-verifier steht nicht auf crates.io, nur in deren Repo;
# die Version muss zu rustls-platform-verifier-android in Cargo.lock passen
ver=$(grep -A1 'name = "rustls-platform-verifier-android"' Cargo.lock | sed -n 's/version = "\(.*\)"/\1/p')
verifier="target/jars/verifier-$ver.aar"
[ -s "$verifier" ] || curl -fsSL -o "$verifier" "https://github.com/rustls/rustls-platform-verifier/raw/1aa691352a5e0c215210dfc9a3c2f2078639dc91/android-release-support/maven/org/rustls/rustls-platform-verifier/$ver/rustls-platform-verifier-$ver.aar"
echo "$(cat bau/verifier.sha256)  $verifier" | shasum -a 256 -c - >/dev/null || { echo "Prüfsumme von $verifier passt nicht: Bei neuer Version prüfen und bau/verifier.sha256 nachziehen"; exit 1; }
unzip -q "$verifier" -d "$work/verifier"
# Git Bash hält den Klassenpfad sonst für einen eigenen Pfad und schreibt ihn um
MSYS2_ARG_CONV_EXCL=target kotlinc -nowarn -jvm-target 17 -module-name werkbank_kern -cp "$cp_all" -d "$work/classes" $(find "$work/src" -name '*.kt')
(cd "$work/classes" && unzip -qo "$work/verifier/classes.jar")
(cd "$work/classes" && command jar --create --file "$aar/classes.jar" --date=2026-01-01T00:00:00Z .)

# Unverschlüsselt geht nur zweierlei: die Sperrlisten der Zertifizierungsstellen (die Liste kommt vom Verifier; ohne sie fiele die Prüfung stumm aus)
# und der eigene Medienserver auf 127.0.0.1. Über das Manifest gilt das in der App von selbst
mkdir -p "$aar/res/xml"
awk '/<domain-config cleartextTrafficPermitted="true">/ && !d { print; print "    <domain includeSubdomains=\"false\">127.0.0.1</domain>"; d=1; next } { print } END { exit !d }' "$work/verifier/res/xml/network_security_config.xml" > "$aar/res/xml/werkbank_kern_netz.xml"
echo 'int xml werkbank_kern_netz 0x0' > "$aar/R.txt"
printf '<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="at.ittrail.werkbank.kern">\n    <uses-sdk android:minSdkVersion="%s" />\n    <uses-permission android:name="android.permission.INTERNET" />\n    <application android:networkSecurityConfig="@xml/werkbank_kern_netz" />\n</manifest>\n' "$api" > "$aar/AndroidManifest.xml"
cp kern/android/consumer-rules.pro "$aar/proguard.txt"
# Mit fremden, nicht festgeschriebenen Änderungen im Baum ist es nicht dieser Stand, und das soll man sehen
git describe --always --abbrev=40 --exclude='*' --dirty=+geändert > "$aar/STAND"
command jar --create --no-manifest --file "$work/fertig.aar" --date=2026-01-01T00:00:00Z -C "$aar" .
node bau/lizenzen.mjs aarch64-linux-android ausgabe/lizenzen
mv "$work/fertig.aar" ausgabe/werkbank-kern.aar
echo "$(($(wc -c < ausgabe/werkbank-kern.aar))) ausgabe/werkbank-kern.aar"
