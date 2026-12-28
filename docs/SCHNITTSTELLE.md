# Client-Kern: Aufbau und Schnittstelle

Die Apps sind reine Clients. Sie koppeln sich mit einer Werkbank (Desktop oder Dienst), sehen, was dort freigegeben ist, und bedienen es. Sie bieten selbst nichts an. Maßgeblich für alles auf der Leitung ist `werkbank/docs/VERBINDUNGEN.md` und der Code in `werkbank/src/remote`; hier steht nur, was dazukommt.

## Warum Rust
Verlangt sind TLS 1.3 mit eigenem Zertifikat auf beiden Seiten **innerhalb** eines WebSockets und darin HTTP/2. Weder `Network.framework` noch `SSLEngine`/OkHttp geben das zusammen her, und zweimal gebaut wären es zwei Sicherheitsprüfungen. Oberfläche, Terminal, Kamera, Schlüsselspeicher und Hintergrundverhalten bleiben auf jeder Seite nativ: SwiftUI und Jetpack Compose.

## Aufbau
| Ordner | Inhalt |
|---|---|
| `leitung/` | Crate `werkbank-leitung`: Ausweis, Proxy, Leitung, TLS, Kopplung, HTTP/2, Stand. Kennt weder UniFFI noch Apps |
| `kern/` | Crate `werkbank-kern`: die Schnittstelle für die Apps (UniFFI), Zustand, Terminals, Dateien, Tunnel, Demo |
| `demo/` | erfundene Daten für Vorschau, Bildschirmfotos und App-Prüfung, aus `werkbank/src/renderer/demo.ts` erzeugt, deutsch und englisch |
| `texte/{de,en}/*.json` | alle Texte beider Apps, gleiches Format wie `werkbank/src/shared/i18n`. Was es dort schon gibt, heißt hier gleich und lautet gleich |
| `gestaltung/` | Farben, Zeichen, Schriften, Lackmuster als Daten |
| `bau/` | `ios.sh` → `ausgabe/ios` (Swift-Paket mit XCFramework); `android.sh` → `ausgabe/werkbank-kern.aar` (arm64-v8a, armeabi-v7a, x86_64; 16-KB-Seiten); beide mit den Lizenztexten der Rust-Pakete; `texte.mjs` prüft die Texte, die beide Apps selbst als JSON lesen; `gestaltung.mjs` → Swift und Kotlin |

Bibliotheken: `tokio`, `rustls` (ring) mit `tokio-rustls`, `h2`, `tokio-tungstenite`, `rcgen` oder eigener DER-Bau, `uniffi`. Äußeres TLS zum Proxy prüft wie üblich gegen die Stammzertifikate des Geräts (`rustls-platform-verifier`).

## Sicherheit
- Der Proxy gilt als Gegner. Inneres TLS prüft allein die Kennung der Gegenstelle (SHA-256 ihres öffentlichen Schlüssels), nie Namen oder Aussteller. TLS 1.3, ALPN `h2`, keine Wiederaufnahme, kein 0-RTT.
- **Der private Schlüssel verlässt den Sicherheitsspeicher des Geräts nicht:** Secure Enclave (iOS) und Android Keystore (StrongBox, wo vorhanden) können P-256. Die App reicht dem Kern einen `Ausweis`, der nur signiert. Damit unterschreibt der Kern Zertifikat, Proxy-Anmeldung und TLS. Hat ein Gerät keinen solchen Speicher (Simulator), liegt der Schlüssel im Schlüsselbund beziehungsweise im Software-Keystore.
- Beide Menschen vergleichen sechs Ziffern, auch am Handy. Keine Abkürzung nach dem Scannen.
- Was von drüben kommt, ist fremder Inhalt: Längen und Formen prüfen wie `routes.ts`, Steuerzeichen aus Namen und Pfaden entfernen, Mengen begrenzen, Dateinamen säubern.
- Link, Ziffern, Terminalinhalt, Pfade, Namen stehen in keinem Protokoll. Der zwischengespeicherte Stand (damit offline etwas zu sehen ist) enthält Projekte, Sitzungstitel und Kontakte: verschlüsselt mit einem Schlüssel aus dem Sicherheitsspeicher, von Sicherungen ausgenommen, beim Trennen gelöscht.
- Der örtliche Server für Videos und Web-Apps hört nur auf 127.0.0.1. Andere Apps auf dem Gerät erreichen das auch: Darum beginnt jeder Pfad mit einem zufälligen Geheimnis (192 Bit), und getunnelte Web-Apps, bei denen das nicht geht, bekommen einen Port nur, solange sie zu sehen sind, mit Prüfung von `Host`, `Origin` und `Sec-Fetch-Site`.
  - Geprüft wird jede Anfrage, denn jede Verbindung trägt nur eine: Der Kern setzt `Connection: close` und lässt nichts Zweites durch. Ausgenommen sind WebSockets, sobald der Server umgeschaltet hat, und TLS, in das der Kern nicht hineinsieht; dort prüft der Browser das Zertifikat. Unklare Köpfe bekommen 400, `Transfer-Encoding` 411. Eine Anmeldung mit NTLM braucht eine bleibende Verbindung und geht so nicht.
  - Hat nach einer Pause eine andere App den Port, bekommen alle Medien neue Geheimnisse; alte Adressen antworten mit 404, die App fragt `media_url` neu.
- Kopien von Dateien liegen unverschlüsselt im Zwischenspeicher der App. Sie gehen, sobald eine Seite die Kopplung aufhebt. Größen: Vorschaubilder bis 8 MB, Assets bis zum Doppelten der gemeldeten Größe (mindestens 200 MB), nichts über 1 GB.

## Nur Client
- Beim Koppeln und bei `GET /hallo` schickt der Kern den Kopf `x-rolle: client`. Werkbanken ab 1.2 wählen ein solches Gerät nicht an und zeigen es als Handy. Ältere versuchen es weiter; Anrufe an das Gerät (`anruf` ohne `invite`) lehnt der Kern ab.
## Zugangscode für den Proxy (freiwillig)
Ein Betreiber kann seinen Proxy mit einem Code verschließen. Ohne Code bleibt alles wie bisher, `RELAY_PROTOCOL` bleibt 1. Maßgeblich: `werkbank/src/remote/{identity,protocol,relay-client,pairing}.ts`.
- **Code:** 8 bis 64 sichtbare ASCII-Zeichen, kein Leerzeichen, kein Komma.
- **Anmeldung:** Feld `zugang` in „anmeldung“, fehlt ohne Code: `base64url(HMAC-SHA256(Code, pack("werkbank-zugang-1", host, nonce, id)))`, `pack` wie bei der Unterschrift.
  Prüfwert: Code `Werkstatt-7319!`, host `proxy.example`, nonce 43-mal `A`, id 52-mal `a` → `avMCw8w2N5F2jAtb8doN47ACvrWal3Rwz619nP9tlMw`.
- **Ablehnung:** Der Proxy schließt mit 4008, ob der Code fehlt oder falsch ist. Was von beiden, weiß der Client selbst. Nächster Versuch erst nach etwa 5 Minuten oder wenn sich der Code ändert. Zehn falsche in einer Minute sperren die Adresse bis zu deren Ende (4004).
- **Link und QR-Code:** `…#<108 Zeichen>~<base64url(Länge 1 Byte ‖ erste 4 Byte von SHA-256(Code) ‖ Code)>`; ohne Code fehlt „~…“ ganz. Prüfwert für denselben Code: `~D34Pvn1XZXJrc3RhdHQtNzMxOSE`. Passt die Prüfsumme nicht, ist der Link kaputt.
- Der Code aus dem Link gilt erst nur für diese Kopplung und wird gespeichert, wenn sie steht; ein älterer eigener ist damit ersetzt. Ist das Gerät an diesem Proxy gerade angemeldet, zählt sein eigener, und der aus dem Link bleibt unbenutzt. Sonst gilt der aus dem Link, auch wenn schon einer gespeichert ist: So kommt man nach einem Wechsel des Codes mit einer neuen Einladung wieder hinein. Lehnt der Proxy den aus dem Link ab und trägt der Mensch danach einen ein, zählt für diesen Link der eingetragene. Gespeichert je Proxy, verschlüsselt wie die Kopplungen. Er ist ein Geheimnis: nie im Protokoll, nie in der Oberfläche im Klartext.
- Wer koppelt, tippt ihn nie ab. Ändert der Betreiber den Code, sagen die Apps das bei der betroffenen Verbindung und bieten ein Feld dafür an (`set_proxy_code(proxy, code)`, `Peer.proxy_locked`).

## Schnittstelle (`kern/`, UniFFI)
Bezeichner englisch, Werte aus dem Protokoll übersetzt in Aufzählungen. Alles Langsame ist `async`; Rückrufe kommen gebündelt von einem Hintergrund-Thread und nie unter einer Sperre des Kerns. Maßgeblich sind die Dateien selbst, jede Funktion ist dort beschrieben:

| Datei | Inhalt |
|---|---|
| `kern/src/client.rs` | `Client`: Leben, Stand, Koppeln, Aufrufe, Dateien, Web-Apps |
| `kern/src/term.rs` | `Term`: `write`, `paste`, `runs_at_once`, `send_prompt`, `resize`, `take_size`, `detach` |
| `kern/src/traits.rs` | Was die App mitgibt: `Identity`, `Vault`, `Watcher`, `TermSink`, `UploadProgress` |
| `kern/src/types.rs` | Alle Einträge und Aufzählungen |
| `kern/src/unsent.rs` | `Unsent`: Getipptes, das nicht ankam |

- **Namen:** `Phrase` ist ein Textbaustein (Schlüssel und Werte), `WebLink` ein Link. `Text`, `Link` und `Progress` gibt es in SwiftUI und Foundation schon.
- **Fehler:** `Fail` trägt immer eine `Phrase` aus `texte/`, dieselben Schlüssel wie am Desktop. Nennt ein PC einen Schlüssel, den die App nicht kennt, wird daraus `remote.errFailed`.
- **Tafel fertig sortiert:** `board`, `needs_you`, `counts`, `jump` rechnen im Kern. Bei 3000 Sitzungen holt die Oberfläche so nur, was sie zeigt.
- **Zugangscode:** `Peer.proxy_locked` und `proxy_error` sagen, dass er fehlt (`remote.relayCodeNeeded`), falsch ist (`remote.relayCodeWrong`) oder dass der Proxy den mitgelieferten nicht mehr annimmt (`remote.relayCodeExpired`: App aktualisieren oder einen eigenen eintragen); `join` scheitert mit denselben Schlüsseln. In allen drei Fällen bietet die App dasselbe Feld an. `set_proxy_code` nimmt `Peer.proxy` oder `LinkInfo.proxy_host` und verbindet sofort neu.
- **Terminalgröße:** Es gilt, wer zuletzt tippt. `resize` ist ein Wunsch, `take_size` übernimmt ohne Eingabe. Je Terminal hört eine Senke zu; ein zweites `attach` löst die erste ab.
- **Betriebssystem des PCs:** Aufzählung `Os` mit `Windows`, `Linux`, `Macos` (Protokoll: `win32`, `linux`, `darwin`; fehlt die Angabe oder ist sie unbekannt, gilt `Windows`). Sie steht in `Peer.os` und `TermInfo.os`, und `Client::os_of(id)` nennt sie zu jeder Kennung, sofort und auch ohne Verbindung. Der Terminal-Baustein braucht sie beim Anlegen, also vor `attach`: ConPTY-Verhalten nur bei `Windows`.
- **Anfang und Ende des Verlaufs:** Jedes Anhängen, auch das von selbst nach einem Abriss, beginnt mit genau einem von beiden: `TermSink::reset()` (alles kommt neu, Bildschirm und Rollspeicher leeren) oder `TermSink::resumed()` (Bildschirm behalten, es folgt nur das Verpasste, vielleicht nichts). Dann `size` und `data` beliebig oft, dann `caught_up()`: Alles Nachgereichte ist da, was danach kommt, geschieht gerade. `caught_up` bleibt nur aus, wenn vorher das nächste `reset` oder `resumed` oder `ended` oder `away` kommt. Bis dahin gilt für die App: Antworten, die der Terminal-Baustein von selbst gibt (Cursorposition, Gerätekennung, Farben), nicht an `write` geben, denn die Fragen im Verlauf sind längst beantwortet; nicht läuten; erst danach zeigen und ans Ende rollen.
- **Gerade nicht zu haben:** `TermSink::away()` heißt, dass es das Terminal am PC nicht gibt oder es nicht freigegeben ist. Das kommt, wenn eine Freigabe wegfällt oder der PC neu gestartet hat. Welches von beiden, sagt der PC mit Absicht nicht: Es verriete, was in einem nicht freigegebenen Projekt läuft. Es ist kein Ende. Die App lässt den Bildschirm stehen, zeigt `remote.errRefused`, sperrt das Tippen und bleibt angehängt. Kommt es wieder, folgt von selbst `reset` oder `resumed`, sonst vielleicht noch `ended`. Je Verschwinden kommt es einmal. `ended(code)` heißt immer: Das Programm ist wirklich zu Ende. Was trotzdem getippt wird, kommt sofort als `Unsent` mit `remote.errRefused` zurück.
- **Getipptes, das nicht ankam:** `Watcher::unsent(Unsent)` kommt je Terminal gebündelt, statt einer `message`. Was ein Terminal von selbst schickt (Antworten auf Abfragen, Blick, Maus), zählt nicht. Die App zeigt es am Terminal `id()` oder in der Meldungszeile:
  - `maybe_arrived()` nein: `app.unsent`, dahinter `why()`. Es ging sicher nicht hinaus.
  - `maybe_arrived()` ja: nur `why()`. Es riss dabei ab, oder der Text steht am PC und nur das Enter fehlt. Der Satz sagt, was zu tun ist.
  - `can_send_again()` ja: ein Knopf `app.sendAgain`, der `send_again()` ruft. Das wirkt nur einmal. Von selbst darf die App es nie rufen, auch nicht nach dem Wiederverbinden: Es könnte schon angekommen sein, oder der Mensch will es nicht mehr. Getippte Tasten prüft dabei niemand; solange die Sitzung auf eine Antwort wartet, gehört der Knopf darum gesperrt.
  - `text()` kann ein Passwort sein: nur zeigen oder kopieren, wenn der Mensch es verlangt, nie protokollieren, nie speichern. `Unsent` ist darum ein Objekt und kein Eintrag, den `print` und `toString` ausschreiben.
- **Abschicken:** Ein Enter bestätigt bei Claude, was dort gerade gefragt wird. `send_prompt` gibt den Auftrag darum als Ganzes an den PC. Der sieht vor dem Einfügen und noch einmal vor dem Enter nach, ob eine Frage offen ist. Das gilt auch für einen leeren Auftrag, der nur Enter heißt. Gelingt es nicht, kommt genau ein `Unsent`:
  - `remote.errAsks`: Es war eine Frage offen, nichts ging hinaus. `text()` ist der Auftrag samt Zeilenende, `can_send_again()` ja; dabei prüft der PC wieder.
  - `remote.errPasted`: Der Text steht in der Eingabe am PC, nur das Enter fehlt. `maybe_arrived()` ja, `text()` ist nur das Zeilenende, `chars()` 0, `can_send_again()` nein, denn sonst stünde er doppelt da. Dasselbe `Unsent` kommt nach `open_session` und `bring_here`, wenn die Sitzung schon lief und dort eine Frage offen war; der Aufruf selbst gelingt.
  - `remote.errLost`: Niemand weiß es. Alle anderen Gründe: Es ging sicher nichts hinaus.
  - Ein PC mit Werkbank 1.1.x prüft nicht selbst. Dort urteilt der Kern nach dem letzten Stand, den er kennt. Geht die Frage zwischen Einfügen und Enter auf und kommt die Meldung davon später als rund 600 ms, erteilt das Enter die Freigabe trotzdem. Das verhindert nur eine neuere Werkbank.
  - Die App sperrt das Abschicken weiter selbst, solange sie von der Frage weiß. Wer eine Frage beantworten will, tippt im Terminal (`write`), das prüft niemand.
  - In einer Shell gibt es keine Freigabe: Dort schickt der Kern das Enter erst, wenn der PC den Text quittiert hat. Reißt die Leitung dazwischen ab oder schläft das Gerät ein, geht es nicht allein hinaus.
  - In der Demo geht mit „Erlaubnis sofort“ („permission now“) im Auftrag einmal je Terminal eine Freigabe genau beim Abschicken auf.
- **Einfügen:** `paste` schickt dieselben Bytes wie ein PC, an dem jemand einfügt: jeden Umbruch als `\r`, auch zwischen Einfügeklammern, und Klammern nur, wenn das Programm sie verlangt. Claude bekommt sie immer. Die App reicht den Text, wie er ist, und setzt selbst keine. In eine Shell geht auch `send_prompt` so, dahinter das Enter.
  - Claude, zsh und bash ab 5.1 halten mehrere Zeilen in der Eingabe, bis jemand Enter drückt.
  - In der PowerShell, der Eingabeaufforderung und älterem bash, auch dem von macOS, läuft jede Zeile sofort los, der Reihe nach. Nur was nach dem letzten Umbruch steht, wartet. Am PC ist es genauso.
  - **Vorher fragen:** Vor jedem `paste`, das ein Mensch auslöst (Taste, Menü, Diktat, Hineinziehen), ruft die App `runs_at_once(text)`. Bei 0 fügt sie ohne Rückfrage ein, sonst fragt sie. `send_prompt` fragt nicht: Dort steht der Text im Schreibfeld, und der Mensch drückt selbst auf Senden.
    - Das Ergebnis ist die Zahl der Zeilen, die sofort liefen, eine je Umbruch: `a\n` ist 1, `a\nb` auch 1, `a\nb\n` ist 2. Es urteilt nach demselben Wissen wie `paste` selbst. Claude, zsh und neues bash ergeben 0.
    - Der Aufruf ist `async` und hält die Oberfläche nicht auf. Meist steht die Antwort sofort fest. Gleich nach dem Öffnen fragt der Kern erst den PC, höchstens eine Sekunde. Weiß es dann niemand, zählt er die Zeilen, und die App fragt.
    - Der Titel nennt alle Zeilen, auch die wartende: `n` = Ergebnis, dazu 1, wenn der Text nicht mit einem Umbruch (`\n` oder `\r`) endet. `app.pasteRunsTitle` mit `n`, darunter bei `n` = 1 `app.pasteRunsOne`, sonst mit Umbruch am Ende `app.pasteRunsAll`, ohne `app.pasteRunsRest`.
    - Dazwischen steht der Text, höchstens sechs Zeilen in Festbreite. Knöpfe: `app.pasteRunsGo` und `common.cancel`; Einfügen ist nicht die Vorgabe.
- **Antworten auf eine offene Frage:** `Term.answer` statt `write`. Claude kann zwei Freigaben hintereinander stellen, und über eine langsame Leitung träfe der zweite Tipp auf „1“ sonst eine Frage, die noch niemand gesehen hat.
  - `true`: Der PC hat sie ausgeführt, und eins von beidem gilt: Die Sitzung wartet auf keine Antwort mehr, oder an der Senke ist die nächste Frage. Das erste neue Bild genügt nicht, denn oft sagt es nur, dass Claude arbeitet. Der Kern wartet deshalb, bis der Stand der Sitzung wechselt, höchstens 1,5 s. Fragt sie dann noch oder wieder, wartet er auf neue Ausgabe, dann auf 300 ms Ruhe und auf einen Hin- und Rückweg zum PC. Kommt nichts Neues, sind es 3 s, bei Dauerausgabe 5 s, jeweils dazu der Weg.
  - `false`: nicht. Den Grund sagt `Watcher.unsent`, und `can_send_again` ist dort immer `false`. `remote.errOffline` heißt, es ging nichts hinaus: keine Leitung, oder das Bild war nach einem Abriss noch nicht wieder aktuell. `remote.errLost` heißt, niemand weiß es: nachsehen lassen, nie von selbst wiederholen. `remote.errRefused` und `remote.errRight`: Der PC nimmt sie nicht an. `remote.errAsked`: Dort steht inzwischen eine andere Frage oder keine mehr, etwa weil jemand am PC oder an einem zweiten Gerät geantwortet hat.
  - `false` ohne `unsent`: Sie ist ausgeführt, nur riss die Leitung vor dem neuen Bild ab, oder das Terminal wurde inzwischen abgehängt. Dasselbe kommt, wenn noch eine andere Antwort läuft oder die Sitzung gerade auf keine wartet, weil Claude arbeitet; diese ging dann nicht hinaus.
  - Die Tasten zum Antworten hängen an `Session.state` (`waitingPermission`, `waitingDialog`, `starting`): Arbeitet Claude, gibt es sie nicht. Tippt jemand, bevor die App den neuen Stand gelesen hat, hält der Kern die Antwort zurück. `write` bleibt immer frei.
  - Die App sperrt ihre Antworttasten, solange der Aufruf läuft, und nach `false` bis zum nächsten `caught_up`, wenn gerade keine Leitung steht.
  - `detach` hält sie nicht auf, sobald der Aufruf begonnen hat.
  - Ob inzwischen jemand am PC geantwortet hat und dort schon die nächste Frage steht, weiß nur der PC. Ab Werkbank 1.3 schickt er zu jeder Frage eine Marke, sobald sie 300 ms ruhig dasteht, und lehnt eine Antwort mit einer anderen ab. Auch `write` schickt sie mit: Getipptes kommt mit `remote.errAsked` zurück, wenn es eine ungesehene Frage träfe. Eine ältere Werkbank prüft das nicht.
  - Davon unberührt gilt die eigene Sperre der App nach einer Antwort: „angekommen“ heißt nicht „gelesen“.
  - In der Demo folgt mit „Zwei Erlaubnisse“ („two permissions“) im Auftrag auf das erste Ja sofort die zweite Frage. `answer` braucht dort immer etwa 1,5 s bis zur Quittung.
- **Verbrauch:** Limits gehören zum Claude-Konto, Tokens zum PC. Es reisen nur Summen, nie Verläufe.
  - `accounts` nennt sofort und auch ohne Verbindung jedes Konto einmal, gleich auf wie vielen PCs es benutzt wird; je Limit gilt der jüngste Wert. Vorne steht das Konto, das seinem Limit am nächsten ist. Abgelaufenes fehlt. Darum fragt die App auch ohne Meldung jede Minute neu; meldet ein PC etwas Neues, kommt `Part::Usage`. Ein Konto ohne Namen und Tarif heißt `usage.account`.
  - `usage(peer, edges)` zählt Tokens zwischen den Grenzen, für einen PC oder alle zusammen: 2 bis 400 aufsteigende Zeiten in Millisekunden ergeben einen Abschnitt weniger. Die Grenzen rechnet die App, denn „heute“ und „diese Woche“ gelten in der Zeitzone dessen, der hinsieht. Regeln und Prüffälle stehen in `werkbank/src/shared/verbrauch.ts`, beide Apps haben dieselben.
  - `Tokens.output` enthält `agents`. Eingabe und Cache stehen für sich und gehören nie in dieselbe Summe, sie sind um Größenordnungen höher.
  - `ready` unter 1: Ein PC liest seine Verläufe noch, die Zahlen wachsen. Dann alle drei Sekunden fragen, sonst jede Minute, und nur, solange jemand hinsieht.
  - `notes` sind fertige Sätze: welcher PC fehlt (nicht erreichbar, braucht ein Update, hat nicht geantwortet) und von welchem nur freigegebene Projekte zählen. Ein PC, der länger als 20 s braucht, hält die anderen nicht auf.
- **Suche in Antworten:** `search` findet eigene Nachrichten, `search_answers` das, was Claude geschrieben hat. Beide Aufrufe laufen nebeneinander; die Antworten kommen später und stehen unter allem anderen.
  - Ab zwei Zeichen, 120 ms nach dem letzten Tastendruck. Eine neue Eingabe gibt den alten Aufruf auf. Am Desktop stehen, solange es Antworten gibt, höchstens sechs andere Treffer darüber und dahinter `palette.showAll`. Höchstens 80 Stellen, das Jüngste zuerst, wörtlich Gefundenes (`exact`) um 30 Tage bevorzugt; die Reihenfolge lässt die App stehen.
  - PCs, die nicht erreichbar oder zu alt sind, fehlen ohne Fehler. Scheitert der Aufruf ganz, bleiben die übrigen Treffer stehen.
  - **Sprung:** `history(hit.session_id, hit.before)` endet mit dem Abschnitt der Stelle. Es ist die Nachricht von Claude mit demselben `at` wie der Treffer. Von dort blättert die App nach oben wie sonst; nach unten kommt sie mit `history(id, None)` ans Ende (`session.spotEnd`). Fehlt die Nachricht, heißt es `session.spotGone`.
- **Subagents und Dateien im Verlauf:** `Turn.agents` und `Turn.assets` gehören zu ihrer Nachricht, `History.now` steht nur am Ende. Ältere PCs nennen nichts davon, dann sieht der Verlauf aus wie bisher.
  - **Zeile eines Subagents:** über dem Text der Antwort, zu der er gehört, zugeklappt: `title` (leer = `session.agent`), darunter klein Modell, Dauer (`until - at`, unter einer Minute `session.seconds`) und Zustand (`session.agentRuns`, `agentDone`, `agentStopped`). Der Zustand steht als Wort da, nicht nur als Farbe.
  - **Aufgeklappt** steht darunter, eingerückt, `agent_history(session, agent.id, None)`: zuerst `session.agentBrief`, für sich noch einmal zugeklappt, dann seine Antworten wie im Verlauf. `before` über 0 heißt `session.older`. In seinen Antworten können wieder Subagents stehen, auch die lassen sich aufklappen. Nichts da: `session.agentEmpty`.
  - Solange er läuft und offen und zu sehen ist, alle drei Sekunden neu fragen, danach noch einmal. Wird aus `now` eine Antwort, bleibt er dort offen: Gemerkt wird nach Sitzung und Kennung, nicht nach der Stelle.
  - **`now`:** unter der letzten Nachricht, solange `Session.live` arbeitet: `session.working` mit `session.steps`, darunter seine Subagents. Arbeitet sie nicht mehr, bleiben nur die Subagents stehen, falls welche da sind.
  - **`assets`** sind Kennungen: Gezeigt wird, was `asset(id)` kennt, in dieser Reihenfolge, unter dem Text (bei dir: unter deiner Nachricht) unter dem Namen `session.assets`. Bilder als Vorschau, alles andere als Zeile mit Zeichen und Namen; ein Tipp öffnet es wie auf der Seite Assets. Der Index am PC findet Neues manchmal erst Sekunden später: Meldet der Kern `Part::Finds`, kommt es nach.
  - Auf- und Zuklappen und Nachkommendes dürfen nichts verschieben, was darüber steht und gelesen wird.
- **Limit:** Bleibt eine Sitzung am Limit des Kontos stehen, hat sie `Session.limit`, und `Session.state` ist `AtLimit`, `LimitOver` oder `GoesOn`.
  - Diese drei stehen anstelle von `Ready`, `ReadyElsewhere` und `Parked`. Wer bisher daran erkannte, ob sie offen ist, fragt stattdessen `live`. „Fertig“ und alles, was arbeitet oder wartet, geht vor.
  - Texte: `common.statusLimit` ({when} = `limit.resets`), `common.statusLimitOver`, `common.statusGoesOn` ({when} = `limit.again`). Der Kern meldet `Part::Sessions` auch, wenn das Limit abläuft und der PC dazu nichts schickt.
  - `set_go_on(session, on)` schaltet das Weitermachen, frei nach `Rights.plan`. Läuft sie inzwischen, scheitert es mit `plan.notStopped`.
- **Zeitpläne:** `plans(project)` und `plan(id)` liefern sofort, auch ohne Verbindung; Änderungen meldet `Part::Plans`, die Zahl steht in `Counts.plans`.
  - **Zeit:** `time`, `days` und `date` gelten am PC, dessen Uhr anders gehen kann. Angezeigt wird darum nur `Plan.next`, nie etwas selbst Gerechnetes, und im Formular steht `plan.timeThere`.
  - **Rechte:** Alles Ändern und `set_go_on` hängen nur an `Rights.plan`. Fehlt es bei `work` = `true`, ist die Werkbank dort zu alt: `plan.needsUpdate` mit `Rights.pc` als {name}.
  - `save_plan(PlanInput)` legt an (`id` fehlt) oder ändert und liefert die Kennung. `plan_problem` sagt sofort, was fehlt. Ob ein einmaliger Zeitpunkt schon vorbei ist, sagt erst der PC (`plan.past`), auch bei `set_plan(id, true)`.
  - Vorgabe für einen neuen Plan wie am Desktop: 07:00, Montag bis Freitag, `days` = [1], `date` = morgen, eingeschaltet.
  - `remove_plan(id)`, danach holt `undo(id)` ihn samt Läufen zurück.
  - `PlanRun.why` ist ein fertiger Satz. `session_id` führt zur Sitzung, solange `session` sie kennt.
- **Neues in alten Ständen:** Kennt ein PC diese Dinge nicht, sind Pläne und Limits leer. Schickt ein neuerer PC eine unbekannte Wiederholung, gilt der Plan als einmalig, und `next` stimmt trotzdem; ein unbekanntes Limit fehlt.
- **Aufgegebene Aufrufe:** Gibt die App einen `async`-Aufruf auf, bevor die Leitung steht, geht er nie hinaus. Ist er schon unterwegs, läuft er drüben zu Ende. Dasselbe gilt für Anfragen eines Browsers an eine Web-App: Legt er auf, während die Leitung fehlt, kommt am PC nichts Ausführbares an: von einer kleinen Anfrage gar nichts, von einer großen höchstens ein Anfang ohne Ende.
- **Trennung laut Proxy:** `Peer.said_removed` heißt, der Proxy meldet das Ende der Verbindung, kann es aber nicht belegen. Der PC bleibt in der Liste und kommt von selbst wieder, wenn es nicht stimmt. Anzeigen mit `remote.saidRemoved` und `remote.saidRemovedText`, anbieten: Trennen (`remove_peer`).
- **Senke:** Beim Abhängen lässt der Kern sie sofort los. Was er da noch gesammelt hatte, kommt beim nächsten Anhängen mit `resume` von selbst nach.
- **Web-Apps:** Eine Adresse aus `local_url` gilt, solange die App offen ist. Fehlt das Netz länger, geht der Port zu und danach unter derselben Nummer wieder auf; die Seite muss nur neu laden.
- **Nachsehen im Hintergrund:** `glance` legt am Ende auf, außer die App ist vorne (letzter Aufruf `foreground(true)`), auch wenn sie erst währenddessen nach vorne kam.
- **Nicht vom Hauptthread:** `Client::new`, `stop` und `foreground(false)` lesen oder schreiben auf der Platte.
- **Demo:** `Client::demo` hat dieselbe Schnittstelle mit erfundenen Daten und ohne Netz. Der „Büro-PC“ darin läuft unter Linux, die anderen unter Windows. Szenen: `voll`, `leer`, `ziffern`, `warten`, `offline`, `ansehen`, `zustaende`, `viele`, `limit` (zwei Sitzungen stehen am Limit, eine macht von selbst weiter), `alt` (die PCs kennen Zeitpläne, `set_go_on` und die Suche in Antworten nicht). In `viele` findet `search_answers` mit „Blitzableiter“ („lightning rod“) eine Stelle weit hinten im langen Verlauf.

## Verhalten
- **Verbinden:** Vordergrund → sofort wählen; Abriss → neu mit 0,5 s bis 30 s und Zufall, bei Netzwechsel sofort. Wartet jemand auf eine Antwort, tippt oder hat ein Terminal offen, wächst der Abstand kurz nach einem Abriss nur bis 2 s. Hintergrund → iOS gibt die Leitung nach Ablauf der Restzeit sauber auf, Android hält sie, solange der Vordergrunddienst läuft. Beim Zurückkehren steht der letzte Stand sofort da, der neue ersetzt ihn ohne Sprung.
- **Terminal:** Wiederaufnahme mit `x-ab`, damit ein Funkloch nichts doppelt oder gar nicht zeigt. Eingaben gehen der Reihe nach und gelten erst mit der Quittung als angekommen. Ist nach einem Abriss unklar, ob etwas ankam, wird es **nicht** wiederholt, sondern gemeldet.
- **Sparsam:** Nur Terminals, die zu sehen sind, werden übertragen. Vorschaubilder laden erst, wenn sie ins Bild kommen.

## Bekannte Grenzen
- **Der Proxy lehnt ab** (überlastet, gesperrt, kein Zugang): Der Abstand wächst dann auf 18 bis 30 s, auch wenn jemand wartet; bei falschem Zugangscode sind es rund 5 Minuten. Ein Auftrag gibt nach 15 s mit `remote.errOffline` auf, es ist nichts geschrieben.
- **Werkbank 1.1.x** prüft vor dem Enter nicht selbst, siehe „Abschicken“.
- **`print` und `toString` von `Pairing`** zeigen in Swift und Kotlin die Ziffern, denn UniFFI erzeugt dort gewöhnliche Datenklassen. Apps geben `Pairing` darum nie ins Protokoll.
- **Web-Apps** mit eigenem TLS prüft nur der Browser, Anmeldung mit NTLM geht nicht, siehe „Sicherheit“.

## Prüfen
- `leitung/`: Prüfwerte gegen den TypeScript-Code (Kennung, `pack`, Beweise, Ziffern, Link), erzeugt mit einem Skript aus `werkbank/src/remote`; Fehlerfälle: falsche Kennung, falscher Beweis, vertauschte Rollen, abgelaufene Einladung, übergroße Rahmen, Abriss an jeder Stelle.
- `pruefung/`: der echte Proxy und ein echter `Hub` aus TypeScript (Node) auf der einen, der Rust-Kern auf der anderen Seite: koppeln, Stand, Terminal mit Abriss, 200-MB-Datei in beide Richtungen, Range, Tunnel, Rechteentzug, Trennen.
- `cargo clippy -D warnings`, `cargo deny` (Lizenzen, Sicherheitsmeldungen), `cargo fuzz` oder `proptest` für alles, was Bytes von außen liest.
