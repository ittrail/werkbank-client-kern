# Gestaltung

`gestaltung.json` ist die Quelle für beide Apps. `node bau/gestaltung.mjs` prüft sie (Kontrast, Vergleich mit dem Desktop, Prüfsummen) und schreibt `swift/Gestaltung.swift` und `kotlin/Gestaltung.kt`. Die Apps binden diese Dateien, `schriften/` und `bilder/` von hier ein und ändern sie nicht.

## Schriften und Muster

Unverändert übernommen, SHA-256 der Dateien:

| Datei | SHA-256 |
|---|---|
| CascadiaMono-Bold.ttf | `b22cb603ed23cac36e8444846e1841caca21719a5e852780a8d37ae7a49b0a36` |
| CascadiaMono-OFL.txt | `51882cd3cdba4e16f220f44ddb08a635c38c44ea6e0975db2574f4be6f958238` |
| CascadiaMono-Regular.ttf | `06520d032ec274fa5040b22c6f4a1d829081b24ba40b2da56dae89bf10c7b481` |
| D-DIN-Bold.ttf | `69cc46d24509802693a2a5f6e1b18bcad65f8baf5fd3c08b9bd364beb2a8bdd5` |
| D-DIN-OFL.txt | `59e505e11e6da3ac3020eb6b4163f4d0382524183db660bf52a08234c764b2e5` |
| D-DIN.ttf | `705bece88e33c8f86d0ace0c7d93ee143b745cba7a99643753a4f91c3c22e204` |
| D-DINCondensed-Bold.ttf | `664e694799db84a910f08edc717916763a2e3f23ee44b4530769968768b34293` |
| hammerschlag.png | `348720b8d3885879de7e683f4e174d5eec90b4d7a8fa12daaff3afa392796356` |
| lochwand.png | `e39ef64b11d74828ad06d65f35efa2abe6652cc02f87827d6849cf549f2b539b` |

- **D-DIN** (Datto Inc., 2017), SIL Open Font License 1.1, Text in `D-DIN-OFL.txt`. Quelle: github.com/amcchord/datto-d-din, Stand `e199c8441e758d6e492cd01ef52c3c67ba4bae26`. Der CC-BY-SA-Text in jenem Ordner gilt nur der Beschreibung der Schrift, nicht der Schrift.
- **Cascadia Mono** (Microsoft), SIL Open Font License 1.1, Text in `CascadiaMono-OFL.txt`. Quelle: github.com/microsoft/cascadia-code, Ausgabe v2407.24, `CascadiaCode-2407.24.zip`, Ordner `ttf/static`.
- **hammerschlag.png**, **lochwand.png**: eigene Muster aus `werkbank/src/renderer/img`.

Die OFL verlangt, dass ihr Text mit der Schrift ausgeliefert wird. Beide Texte gehören deshalb in die Lizenzseite der Apps.
