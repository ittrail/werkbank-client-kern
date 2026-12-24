#!/bin/bash
# Baut den Kern für den Mac, erzeugt die Swift-Bindung und lässt probe/main.swift dagegen laufen
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/probe-swift; rm -rf "$out"; mkdir -p "$out/ffi"
[ -s target/gegenseite.mjs ] || node pruefung/bauen.mjs
cargo build --release -q -p werkbank-kern --lib
lib=target/release/libwerkbank_kern.a
gen() { cargo run --release -q -p bindgen --bin uniffi-bindgen-swift -- "$lib" "$@"; }
gen "$out" --swift-sources
gen "$out/ffi" --headers
gen "$out/ffi" --modulemap --module-name WerkbankKernFFI --modulemap-filename module.modulemap
swiftc -O -swift-version 6 -I "$out/ffi" "$out/WerkbankKern.swift" probe/main.swift "$lib" -framework Security -framework CoreFoundation -framework SystemConfiguration -o "$out/probe"
"$out/probe"
