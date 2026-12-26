# Werkbank Client-Kern

Was die Apps von [Werkbank](https://github.com/ittrail/werkbank) für [iPhone und iPad](https://github.com/ittrail/werkbank-ios) und für
[Android](https://github.com/ittrail/werkbank-android) gemeinsam haben: das Verbindungsprotokoll in Rust mit Bindungen für Swift und Kotlin, die Texte
und die Gestaltung. Eine Anwendung für sich ist das nicht.

**Website:** <https://werkbank.ittrail.at> · **English:** [README.md](README.md) · [Sicherheit](SECURITY.md) · [Mitarbeiten](CONTRIBUTING.md) ·
[Änderungen](CHANGELOG.md)

- [docs/SCHNITTSTELLE.md](docs/SCHNITTSTELLE.md): Aufbau, Sicherheit, Schnittstelle für die Apps
- [docs/GESTALTUNG.md](docs/GESTALTUNG.md): wie die Apps aussehen und sich bedienen

| Ordner | Inhalt |
|---|---|
| `leitung/` | Protokoll: Anmeldung am Proxy, Tunnel, Kopplung, Stand, Terminals, Dateien |
| `kern/` | Schnittstelle für die Apps (UniFFI), Zwischenspeicher, Medien und Web-Apps auf 127.0.0.1, Beispieldaten |
| `pruefung/`, `kern/tests/` | Gegenproben mit dem echten Proxy und einer echten Werkbank, alles auf 127.0.0.1 |
| `probe/` | Prüfprogramme in Swift und Kotlin, die die erzeugten Bindungen benutzen |
| `texte/` | Alle Sätze beider Apps, Deutsch und Englisch |
| `gestaltung/` | Farben, Zeichen, Maße, Schriften, Muster |
| `demo/` | Quelle der Beispieldaten |
| `ausgabe/` | Fertige Bibliotheken, nicht im Repo |

## Der öffentliche Proxy

Voreingestellt ist der öffentliche Proxy, den die IT-Trail GmbH betreibt (`werkbank-proxy.ittrail.cloud`). Er bleibt bis auf Weiteres online, kann aber
jederzeit offline gehen. Eine Garantie für den Betrieb gibt es nicht. Wer unabhängig sein will, betreibt einen eigenen mit
[werkbank-proxy](https://github.com/ittrail/werkbank-proxy). Der Zugangscode in `leitung/src/ident.rs` (`Standard`) gehört zu diesem öffentlichen Proxy und
ist kein Geheimnis.

## Bauen (auf dem Mac)

Du brauchst einen Mac mit Xcode 27, [Rust](https://rustup.rs) ab 1.95 und Node.js ab 22.12. Für Android dazu ein JDK 21, `kotlinc` und das Android-SDK mit
NDK 28 oder neuer; `bau/android.sh` sucht sie in den Ordnern von Homebrew, sonst über `ANDROID_HOME`, `ANDROID_NDK_HOME` und `JAVA_HOME`. Nachbarordner braucht
der Bau keine, nur die Prüfungen.

```sh
git clone https://github.com/ittrail/werkbank-client-kern.git
cd werkbank-client-kern
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
bau/ios.sh        # ausgabe/ios: Swift-Paket WerkbankKern, iOS 18, Gerät und Simulator arm64
bau/android.sh    # ausgabe/werkbank-kern.aar: arm64-v8a, armeabi-v7a, x86_64, ab API 29, 16-KB-Seiten
```

Android braucht in der App zusätzlich `net.java.dev.jna:jna:5.19.1@aar` (Apache-2.0) und `org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0` (Apache-2.0) und ruft `Kern.init(context)` in `Application.onCreate`.

Beide Skripte legen die Lizenztexte aller Rust-Pakete dazu, die in der Bibliothek stecken: `ausgabe/ios/lizenzen` und `ausgabe/lizenzen`, je Paket eine `.txt` und dazu `liste.tsv` (Name, Lizenz, Datei). Fehlt zu einem Paket der Text, bricht der Bau ab. JNA, Kotlin und die Schriften tragen die Apps selbst ein.

## Prüfen

```sh
node pruefung/bauen.mjs                                   # Gegenseite; braucht ../werkbank und ../werkbank-proxy mit node_modules
export PW_ORDNER=<Ordner mit playwright in node_modules>  # nur für web_app_im_browser: Chromium, Firefox und WebKit gegen den Tunnel zu Web-Apps
pruefung/test.sh -- --include-ignored && cargo clippy --all-targets -- -D warnings && cargo deny check
probe/swift.sh && probe/kotlin.sh
probe/android.sh                                          # Tests des Kerns auf einem eigenen Emulator: Dort meldet das System aufgelegte Verbindungen anders als auf dem Mac
node bau/texte.mjs --nutzung ../werkbank-ios ../werkbank-android/app/src
swift bau/rechtschreibung.swift
node bau/gestaltung.mjs --pruefen
```

Der Test `vergleich_mit_typescript` vergleicht nur etwas, wenn `WB_VERGLEICH` gesetzt ist. Ohne das ist er grün, ohne etwas zu prüfen. Der Aufruf steht in [CONTRIBUTING.md](CONTRIBUTING.md#checks).

## Die fertigen Apps mit einer Gegenstelle verbinden (auf dem Mac)

`node probe/gegenstelle.mjs` startet einen eigenen Proxy mit erfundenem Zugangscode und eine Werkbank mit Beispielinhalt, beides nur auf 127.0.0.1. Beim Start nennt es Port und Befehle: neue Einladung, Ziffern, Bestätigen, Leitung kappen, Proxy weg und wieder da, Zugangscode ändern. Zum Projekt gehören ein Dokument, das von selbst Adressen öffnen will (`Falle.html`), und eine laufende Web-App (`Kassenprobe`). `--code <Code>` nimmt einen anderen, `--offen` keinen. Braucht einmal `node pruefung/bauen.mjs`.

- **Adresse im Link:** `werkbank://koppeln/127.0.0.1:<Port>#…`. Ohne TLS wählt der Kern nur 127.0.0.1, localhost und [::1] an, alles andere mit TLS und gültigem Zertifikat. 10.0.2.2 geht darum nicht.
- **iOS-Simulator:** teilt sich 127.0.0.1 mit dem Mac, nichts einzustellen.
- **Android-Emulator:** `adb reverse tcp:<Port> tcp:<Port>`, nach jedem Neustart des Emulators erneut. Der Link bleibt gleich. Auch ein echtes Android-Gerät am USB-Kabel geht so.
- **Mit TLS, wie vor dem echten Proxy:** `node probe/tls.mjs <Port des Proxys> <Ordner>` stellt vier Server davor: gültig, abgelaufen, falscher Name, fremde Prüfstelle. Die eigene Prüfstelle entsteht für diesen Lauf und muss in Simulator oder Emulator eingetragen werden. Braucht `openssl`.
- **Eine Frage geht im falschen Augenblick auf:** `frage-still` öffnet am PC eine Freigabe, von der das Handy noch nichts weiß, `frage-mitten` erst, wenn der nächste Auftrag schon eingefügt ist. Kein Auftrag darf sie bestätigen. Das prüft der PC selbst, darum braucht es eine Gegenseite mit neuer Werkbank: `WERKBANK=<Ordner> WERKBANK_PROXY=<Ordner> node pruefung/bauen.mjs`.
- **Zwei Freigaben hintereinander:** `zwei-fragen` stellt in der Sitzung „Bestand zählen“ eine Frage und nach der Antwort sofort die nächste. Mit `zwei-fragen/3000` arbeitet Claude dazwischen drei Sekunden, und so lange darf es keine Tasten zum Antworten geben. Dazu macht `verzoegern/3000` die Leitung je Richtung so viele Millisekunden langsam, `verzoegern/0` wieder schnell. `antworten` sagt, welche Taste welche Frage traf. Die zweite darf nur eine bekommen, wenn sie am Handy zu sehen war.
- **Etwas verschwindet am PC:** `entziehen` nimmt die Freigabe für das Projekt laden weg, `freigeben` gibt sie zurück. `neustart/<Sekunden>` beendet die Werkbank und startet sie wieder, mit denselben Sitzungen in neuen Terminals (`t1-1`, `t2-1`).
- **In den Apps ist nichts einzustellen:** Die Leitung geht nicht durch die Netzbibliotheken von iOS und Android; deren Verbot von unverschlüsseltem HTTP betrifft sie nicht.

## Fremde Teile, die nicht über crates.io kommen

**rustls-platform-verifier, Android-Hälfte.** Prüft Zertifikate mit den Mitteln von Android und wird in `werkbank-kern.aar` eingepackt. Die Entwickler veröffentlichen sie nur in ihrem Repo, nicht auf crates.io oder Maven Central.

- Datei: `org.rustls:rustls-platform-verifier:0.2.0` (AAR), passend zu `rustls-platform-verifier-android 0.2.0` in `Cargo.lock`
- Quelle: github.com/rustls/rustls-platform-verifier, Zweig `maven-archive`, Commit `1aa691352a5e0c215210dfc9a3c2f2078639dc91`
- SHA-256: `aa021794230fbc2f0be355999e2cf67398dd563de066a2e17001ffbd0b69101b` (auch in `bau/verifier.sha256`; `bau/android.sh` bricht bei jeder anderen Datei ab)
- Lizenz: MIT oder Apache-2.0
- Geprüft wird nur, dass Datei und Prüfsumme des Repos zusammenpassen. Die Klassen darin sind vorübersetzt und nicht selbst gebaut.

Bei einer neuen Version von `rustls-platform-verifier` Commit, Prüfsumme und diese Angaben nachziehen.

**Schriften und Muster:** Herkunft, Lizenz und Prüfsummen stehen in [gestaltung/README.md](gestaltung/README.md).

## Die Repos

| Repo | Inhalt |
|---|---|
| [werkbank](https://github.com/ittrail/werkbank) | Das Programm mit Fenster. Sein `docs/VERBINDUNGEN.md` beschreibt das Protokoll |
| [werkbank-headless](https://github.com/ittrail/werkbank-headless) | Der Dienst ohne Fenster für Windows, macOS und Linux |
| [werkbank-proxy](https://github.com/ittrail/werkbank-proxy) | Der Vermittler, über den die Geräte einander finden |
| **werkbank-client-kern** (dieses) | Der gemeinsame Rust-Kern der beiden Apps |
| [werkbank-ios](https://github.com/ittrail/werkbank-ios) | Die App für iPhone und iPad |
| [werkbank-android](https://github.com/ittrail/werkbank-android) | Die App für Android |

Werkbank ist ein unabhängiges Projekt. Es gehört nicht zu Anthropic und wird von Anthropic nicht unterstützt.

## Lizenz

[MIT](LICENSE). Schriften und Bibliotheken anderer haben ihre eigenen Lizenzen: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
