#!/bin/bash
# Baut alles unter demo/ neu, was nicht von Hand geschrieben ist: Daten, Bilder, PDF, Word, Film. Läuft auf dem Mac, das Ergebnis liegt im Repo.
# Braucht: Node 22, resvg (cargo install resvg), textutil, sips und swift vom System. Aufruf: bau/demo.sh [Ordner von werkbank]
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(node bau/demo.mjs "${1:-../werkbank}" | tail -1)
for f in demo/bilder/*.svg; do
  n=$(basename "$f" .svg)
  resvg "$f" "$work/$n.png"
  sips -s format jpeg -s formatOptions 72 "$work/$n.png" --out "demo/bilder/$n.jpg" >/dev/null
done
for l in de en; do textutil -convert docx -inputencoding UTF-8 -output "demo/dateien/uebergabe.$l.docx" "$work/uebergabe.$l.html"; done
swift bau/film.swift "$work/leitstand.png" "$work/shot1.png" "$work/shot2.png" demo/dateien/video.mp4
rm -rf "$work"
ls -l demo demo/bilder/*.jpg demo/dateien
