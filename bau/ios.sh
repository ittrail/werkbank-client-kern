#!/bin/bash
# Baut ausgabe/ios: ein lokales Swift-Paket „WerkbankKern“ mit dem Kern für iPhone, iPad und Simulator (arm64).
# In lizenzen/ liegt je Rust-Paket ein Lizenztext für die Lizenzseite der App.
# Läuft auf dem Mac mit Xcode und den Zielen aarch64-apple-ios, aarch64-apple-ios-sim. Einbinden: Paketordner ausgabe/ios zum Projekt hinzufügen.
set -euo pipefail
cd "$(dirname "$0")/.."
export IPHONEOS_DEPLOYMENT_TARGET=18.0
# Fehlermeldungen nennen Quelldateien; der Ordner des Benutzers hat in einer ausgelieferten App nichts verloren
remap="--remap-path-prefix=$(echo "${CARGO_HOME:-$HOME/.cargo}"/registry/src/index*)=crates --remap-path-prefix=$PWD=kern"
work=$(mktemp -d) out=ausgabe/ios new="ausgabe/.ios.$$"
trap 'rm -rf "$work" "$new"' EXIT
mkdir -p "$new/Sources/WerkbankKern"

for t in aarch64-apple-ios aarch64-apple-ios-sim; do RUSTFLAGS="$remap" cargo build --release -q -p werkbank-kern --lib --target "$t"; done
lib=target/aarch64-apple-ios/release/libwerkbank_kern.a

# Die Bindung kommt aus der Bibliothek selbst und passt deshalb immer zu ihr
bindgen() { cargo run --release -q -p bindgen --bin uniffi-bindgen-swift -- "$lib" "$@"; }
bindgen "$new/Sources/WerkbankKern" --swift-sources
# Eigener Unterordner: Sonst überschreiben sich die Modulkarten zweier XCFrameworks im selben Projekt
head="$work/include/WerkbankKernFFI"
bindgen "$head" --headers
# Ohne --xcframework: Das schriebe „framework module“, und das findet clang nur in echten Frameworks, nicht bei Bibliothek mit Kopfdateien
bindgen "$head" --modulemap --module-name WerkbankKernFFI --modulemap-filename module.modulemap

# Was Bibliotheken an Prüfdaten mitbringen, braucht im Paket niemand
for t in aarch64-apple-ios aarch64-apple-ios-sim; do mkdir -p "$work/$t"; cp "target/$t/release/libwerkbank_kern.a" "$work/$t/"; strip -S "$work/$t/libwerkbank_kern.a" 2>/dev/null || true; if grep -qa "$HOME" "$work/$t/libwerkbank_kern.a"; then echo "Pfade des Benutzers in $t"; exit 1; fi; done
xcodebuild -create-xcframework -library "$work/aarch64-apple-ios/libwerkbank_kern.a" -headers "$work/include" -library "$work/aarch64-apple-ios-sim/libwerkbank_kern.a" -headers "$work/include" -output "$new/WerkbankKernFFI.xcframework" >/dev/null

cat > "$new/Package.swift" <<'E'
// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "WerkbankKern",
    platforms: [.iOS(.v18)],
    products: [.library(name: "WerkbankKern", targets: ["WerkbankKern"])],
    targets: [
        .binaryTarget(name: "WerkbankKernFFI", path: "WerkbankKernFFI.xcframework"),
        .target(name: "WerkbankKern", dependencies: ["WerkbankKernFFI"], linkerSettings: [.linkedFramework("Security"), .linkedFramework("CoreFoundation")]),
    ]
)
E
# Mit fremden, nicht festgeschriebenen Änderungen im Baum ist es nicht dieser Stand, und das soll man sehen
git describe --always --abbrev=40 --exclude='*' --dirty=+geändert > "$new/STAND"
node bau/lizenzen.mjs aarch64-apple-ios "$new/lizenzen"
# Erst weitergeben, was eine App auch einbinden kann
for p in iOS "iOS Simulator"; do
  (cd "$new" && xcodebuild build -quiet -scheme WerkbankKern -destination "generic/platform=$p" -derivedDataPath "$work/dd" ARCHS=arm64 CODE_SIGNING_ALLOWED=NO) || { echo "Das Paket übersetzt nicht für $p"; exit 1; }
done
rm -rf "$new/.swiftpm" "$new/.build"
# In einem Zug tauschen, damit ein Bau der App nie ein halbes Paket sieht
rm -rf "$out.alt"; if [ -d "$out" ]; then mv "$out" "$out.alt"; fi; mv "$new" "$out"; rm -rf "$out.alt"
ls -l "$out"/WerkbankKernFFI.xcframework/*/*.a | awk '{print $5, $9}'
