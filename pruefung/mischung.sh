#!/bin/bash
# Alte und neue Werkbank an altem und neuem Proxy: Trennen, Koppeln und Zusehen gehen in jeder Mischung.
# Aufruf: pruefung/mischung.sh <Ordner mit altem werkbank und werkbank-proxy> <Ordner mit neuem werkbank und werkbank-proxy> [Test …]; überall mit node_modules
set -euo pipefail
cd "$(dirname "$0")/.."
old=$(cd "$1" && pwd) new=$(cd "$2" && pwd); shift 2
[ $# -gt 0 ] || set -- trennen rechte terminal_ueber_abrisse system_und_ende
bad=0
for w in "$old" "$new"; do for p in "$old" "$new"; do
  echo "== Werkbank aus $w, Proxy aus $p"
  WERKBANK=$w/werkbank WERKBANK_PROXY=$p/werkbank-proxy node pruefung/bauen.mjs >/dev/null
  if said=$(cargo test -p werkbank-pruefung --test gegenprobe -- --nocapture "$@" 2>&1); then echo "$said" | grep -E "^Beweise|^Werkbank nennt|test result"; else bad=1; echo "$said"; fi
done; done
exit $bad
