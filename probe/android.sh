#!/bin/bash
# Die Tests des Kerns (ohne Gegenstelle) auf Android: Anschlüsse verhalten sich dort anders als auf dem Mac. Legt dafür ein eigenes AVD an und nimmt es wieder weg.
# Braucht: NDK, Emulator und ein Systembild für arm64-v8a (sdkmanager), JDK 21 (brew install openjdk@21). Aufruf: [PORT=5600] probe/android.sh [Filter]
set -euo pipefail
cd "$(dirname "$0")/.."
export ANDROID_HOME=${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools} JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@21}
avd=werkbank-kern port=${PORT:-5590} log=target/android-emulator.log
tools="$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager" adb=("$ANDROID_HOME/platform-tools/adb" -s "emulator-$port")
bin=$(ls -d "${ANDROID_NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)}"/toolchains/llvm/prebuilt/*/bin | head -1)
export CC_aarch64_linux_android="$bin/aarch64-linux-android29-clang" AR_aarch64_linux_android="$bin/llvm-ar" CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/aarch64-linux-android29-clang"
exe=$(cargo test --no-run -q -p werkbank-kern --lib --target aarch64-linux-android --message-format=json | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1)
image=$(cd "$ANDROID_HOME" && ls -d system-images/android-*/*/arm64-v8a | sort -V | tail -1 | tr / ';')
echo no | "$tools" create avd -n $avd -k "$image" > /dev/null 2>&1
"$ANDROID_HOME/emulator/emulator" -avd $avd -port $port -no-window -no-audio -no-boot-anim -no-snapshot -memory 2048 > "$log" 2>&1 & emu=$!
trap 'kill $emu 2> /dev/null; wait $emu || true; "$tools" delete avd -n $avd > /dev/null 2>&1' EXIT
for _ in $(seq 1 90); do [ "$("${adb[@]}" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break; sleep 2; done
# Ein Port sagt nicht, wessen Emulator dort antwortet
[ "$("${adb[@]}" emu avd name 2>/dev/null | head -1 | tr -d '\r')" = $avd ] || { echo "Auf Port $port antwortet ein fremder Emulator. Anderen nehmen: PORT=5600 probe/android.sh"; exit 1; }
echo "Android $("${adb[@]}" shell getprop ro.build.version.release | tr -d '\r'), $image"
"${adb[@]}" push "$exe" /data/local/tmp/kern-test > /dev/null
"${adb[@]}" shell "cd /data/local/tmp && chmod 755 kern-test && ./kern-test ${1:-}"
