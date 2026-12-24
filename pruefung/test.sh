#!/bin/bash
# cargo test mit kurzer Ausgabe. Bei Rot steht der ganze Fehlertext da, und das volle Protokoll bleibt in target/rot/ liegen, auch wenn der nächste Lauf grün ist: Ein Test, der nur einmal rot war, ist sonst nicht mehr zu klären.
# Aufruf: pruefung/test.sh <Argumente von cargo test>. Die Ausgabe nicht noch einmal filtern.
set -uo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/rot
log=target/rot/$(date +%m%d-%H%M%S)-$$.log
cargo test "$@" > "$log" 2>&1; code=$?
if [ $code = 0 ]; then
  grep -E "^test result: .* [1-9][0-9]* passed" "$log" || echo "Kein Test passt auf: $*"
  rm "$log"
else
  grep -vE '^test .* \.\.\. (ok|ignored)$|^ +(Compiling|Checking|Fresh|Finished|Blocking|Downloaded|Downloading) ' "$log"
  echo "ROT ($code). Das ganze Protokoll: $PWD/$log"
fi
exit $code
