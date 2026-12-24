#!/bin/bash
# Alles, was grün sein muss, bevor leitung/ nach main darf. Läuft auf dem Mac; Android braucht das NDK, Linux und Windows brauchen zig (brew install zig), `cargo deny` das gleichnamige Werkzeug (brew install cargo-deny).
set -euo pipefail
cd "$(dirname "$0")/.."
node pruefung/bauen.mjs
cargo clippy --keep-going -p werkbank-leitung -p werkbank-pruefung --all-targets --all-features -- -D warnings
cargo deny check
ndk=${ANDROID_NDK_HOME:-$(ls -d "${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools}"/ndk/* | sort -V | tail -1)}
bin=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/bin | head -1)
for t in aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin aarch64-linux-android armv7-linux-androideabi x86_64-linux-android; do
  low=${t//-/_} up=$(echo "${t//-/_}" | tr a-z A-Z) cc="$bin/${t/armv7-/armv7a-}29-clang"
  case $t in *android*) env "CC_$low=$cc" "AR_$low=$bin/llvm-ar" "CARGO_TARGET_${up}_LINKER=$cc" cargo clippy -q -p werkbank-leitung --target "$t" -- -D warnings ;; *) cargo clippy -q -p werkbank-leitung --target "$t" -- -D warnings ;; esac
  echo "$t in Ordnung"
done
# Ohne Oberfläche, aber auch dort soll die Leitung bauen: Die Tests laufen auf jedem Rechner
for t in x86_64-unknown-linux-gnu:x86_64-linux-gnu x86_64-pc-windows-gnu:x86_64-windows-gnu; do
  z=${t#*:} t=${t%:*}
  env "ZIG_ZIEL=$z" "CC_${t//-/_}=$PWD/pruefung/zig-cc.sh" "AR_${t//-/_}=$bin/llvm-ar" cargo clippy -q -p werkbank-leitung --all-targets --target "$t" -- -D warnings
  echo "$t in Ordnung"
done
pruefung/test.sh --no-fail-fast -p werkbank-leitung -p werkbank-pruefung
