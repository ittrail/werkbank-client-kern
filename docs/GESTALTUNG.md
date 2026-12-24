# Gestaltung der Mobil-Apps

Die App ist nicht die Werkbank im Kleinen. Sie ist das Brett, das man mitnimmt: sehen, wer einen braucht, antworten, die nächste Aufgabe geben, das Ergebnis anschauen, ein Foto dazulegen. Danach steckt man sie wieder ein. Alles, was am Desktop da ist und unterwegs Sinn hat, ist da; was dafür zuerst kommt, ist die Antwort.

Beide Apps sehen gleich aus und fühlen sich auf ihrem System zu Hause an: dieselben Farben, Zeichen, Marken und Worte; Gesten, Menüs, Blätter, Tastatur, Teilen und Zurück vom System.

## Material
Vom Desktop übernommen (`werkbank/src/renderer/styles.css`, Bilder unter `werkbank/src/renderer/img`):
- **Gehäuse** aus Hammerschlaglack (Muster als Kachel) für Kopf- und Fußleiste, die Tafel und am Tablet die Seitenleiste. **Arbeitsfläche** hell (Tag) oder dunkel (Nacht), glatt.
- **Projektmarken:** gelochte Emaille-Scheiben mit zwei Buchstaben, zwölf Farben. Ein kleiner Punkt sagt, auf welchem PC das Projekt liegt.
- **Gelb heißt immer und nur „braucht dich“.** Rot heißt Löschen oder Aufnahme. Kein anderes Element darf gelb oder rot sein, auch keine Warnung und kein Akzent.
- Das Zeichen vor dem Sitzungsnamen ist das von Claude Code: ✳ bereit, ◐/◑ im Wechsel bei der Arbeit.
- Farben, Zeichen (16er-Raster, 1,5 Strich, eckige Enden) und Radien kommen erzeugt aus `gestaltung/`, nie von Hand in den Code.

| | Tag | Nacht |
|---|---|---|
| Lack / hoch / tief / Linie | `#3E5246` `#4C6255` `#2F4036` `#5C7265` | `#222C26` `#2E3A33` `#18201B` `#3D4A42` |
| Schrift auf Lack / leiser | `#F1F4EA` `#D5DED2` | `#E4EAE1` `#A9B6AC` |
| Tisch 1/2/3 | `#F4F6F0` `#E9EDE3` `#DDE3D6` | `#1A211D` `#232B26` `#2F3932` |
| Schrift / leiser / Linie / Linie 2 | `#17201B` `#4B584F` `#C6CFC0` `#87948A` | `#E4EAE1` `#A8B4AB` `#36413A` `#728077` |
| Grün / hell / Schrift darauf | `#1E5B41` `#D5E5D9` `#FFFFFF` | `#8CCBA6` `#2A4336` `#0E2018` |
| Schild / Schrift / Kante | `#FFD02B` `#1C1902` `#D9A900` | ebenso |
| Rot / Schrift darauf | `#A92D20` `#FFFFFF` | `#FF9284` `#2A0A05` |
| Terminal | `#141B17`, Palette aus `renderer/terminals.ts` | `#101613` |

**Schrift:** Fließtext in der Systemschrift. Überschriften, Marken, Zahlen auf Schildern in D-DIN (OFL, mitgeliefert), dem nächsten freien Verwandten der Bahnschrift vom Desktop. Terminal in Cascadia Mono (OFL, mitgeliefert). Alles wächst mit der Schriftgröße des Systems bis 200 %, ohne abgeschnittene Wörter.

**Nicht:** Karten mit Schatten um alles, Farbverläufe, Glas-Effekte auf der Arbeitsfläche, Pillen und Etiketten ohne Aufgabe, Emojis, Großbuchstaben-Überschriften, Leerseiten mit Illustration, erklärende Untertitel zu selbstverständlichen Dingen, Zahlen, die niemand braucht.

## Aufbau am Handy
Fußleiste aus Lack mit drei Einträgen: **Tafel**, **Projekte**, **Suchen**. Oben rechts das Zeichen für Verbindungen (zwei Schilder, dazwischen die Leitung: ganz, unterbrochen, Punkt). Dahinter liegen Verbindungen und Einstellungen.

**Tafel** (Start). Oben auf Lochwand die Marken der laufenden und jüngsten Projekte, waagrecht zu schieben; Tippen filtert die Liste, noch einmal tippen löst. Darunter in dieser Reihenfolge, leere Abschnitte fehlen: das gelbe Schild **Braucht dich**, **Arbeitet gerade**, **Alles andere** nach Tagen. Eine Zeile zeigt Marke, Zeichen, Titel, was los ist oder den letzten Prompt, Alter. Ziehen zum Aktualisieren gibt es nicht, der Stand ist immer der jetzige; ist er es nicht, steht oben, seit wann („Büro-PC ist seit 14:10 nicht erreichbar“). Wischen: Parken oder Gesehen, dahinter das Menü mit allem.

**Sitzung.** Kopf mit Marke, Titel, Zustand. Läuft sie, gibt es zwei Ansichten: **Verlauf** und **Terminal**. Wartet sie auf eine Freigabe, öffnet sie im Terminal, sonst im Verlauf. Der Verlauf ist lesbar gesetzt (Markdown, Tabellen waagrecht schiebbar, Code mit Kopieren), zieht bei neuen Nachrichten nach und springt nicht, wenn man oben liest. Unten das Schreibfeld, bis sechs Zeilen hoch, daneben Beilegen (Foto aufnehmen, aus Fotos, Datei, Asset, Meeting, Kontakt) und Senden. Wohin eine Nachricht geht, ist immer klar: läuft die Sitzung hier, geht sie hinein; schläft sie, weckt sie sie; läuft sie in einem fremden Terminal, bietet das Feld „Hierher holen“ an, mit Rückfrage. Entwürfe bleiben je Sitzung erhalten.

**Terminal.** Ganze Breite, Schrift mit zwei Fingern zu verstellen und gemerkt. Über der Tastatur eine Tastenleiste: Esc, Tab, Umschalt+Tab, Strg (rastet ein), Pfeile, `/`, Einfügen, Tastatur weg. Wartet Claude auf eine Freigabe, stehen dort zuerst 1, 2, 3 und Enter groß, damit man ohne Tastatur antwortet. Auswählen und Kopieren, Links antippbar, Rollen durch den Verlauf mit Schwung. Bestimmt jemand anderes die Größe, wird das Bild verkleinert und ein Knopf übernimmt sie, Texte wie am Desktop. Hardware-Tastatur und Maus gehen vollständig (iPad, Android-Tablet, DeX).

**Projekt.** Kopf mit großer Marke, Name, PC und Ordner; darunter die Bereiche wie am Desktop (Agents, Assets, Laufende Apps, Sitebin, Links, Ansprechpartner, Meetings), leere stehen am Ende und leiser. „Neuer Agent“ ist immer erreichbar: erster Prompt, Ordner, los. Assets als Raster mit Vorschau; öffnen im Vollbild mit Zoom, Teilen, „Einem Agent geben“. Web-Apps öffnen eingebettet durch den Tunnel, mit neu laden, zurück und drehen. Sitebin-Seiten samt Passwort kopieren. Ansprechpartner anrufen und schreiben. Meetings mit Ton, Video, Screenshots, Transkript.

**Suchen.** Ein Feld mit Tastatur sofort offen: Projekte und Sitzungen nach Titel (unscharf wie `shared/fuzzy.ts`), darunter Treffer in allem, was man je geschrieben hat. Zuletzt geöffnete stehen da, bevor man tippt.

**Verbindungen.** Je gekoppeltem PC ein Schild mit Zustand, Recht („Du darfst dort arbeiten“), Punktfarbe, umbenennen, trennen mit Rückfrage. Der Knopf **PC verbinden** öffnet die Kamera.

## Verbinden mit QR-Code
1. **Scannen.** Die Kamera füllt das Bild, ein Rahmen, ein Satz: „Am PC unter Verbindungen auf Einladen drücken, dann den Code hierher halten.“ Darunter „Link einfügen“ für alle, die ihn als Nachricht bekommen haben. Verweigert jemand die Kamera, bleibt dieser Weg, und ein Satz sagt, wo man sie erlaubt. Der Link öffnet die App auch direkt (`werkbank://koppeln/…`). Ein fremder QR-Code wird erkannt und benannt, nicht geöffnet.
2. **Ziffern.** Ein gelbes Schild mit sechs großen Ziffern in zwei Gruppen und dem Namen des PCs: „Zeigt Büro-PC dieselben Ziffern?“ Zwei Knöpfe, „Stimmt überein“ und „Stimmt nicht“. Danach warten auf die Bestätigung am PC, ohne Gelb.
3. **Verbunden.** Die Marken der freigegebenen Projekte hängen sich an die Lochwand. Fertig, kein weiterer Bildschirm.
Beim allerersten Start ist das der Startbildschirm: ein Satz, was die App tut, der Knopf, und wo es am PC und im Dienst (`werkbank pair`) den Code gibt. Darunter „Erst umsehen“ öffnet die Demo mit erfundenen Daten, oben deutlich als Beispiel gekennzeichnet.

## Am Tablet
Ab 700 Punkten Breite die Aufteilung des Desktops: links die Leiste aus Lack mit Suchfeld, Braucht dich und dem Projektbaum, rechts die Arbeitsfläche. Zwei Sitzungen oder Sitzung und Bild nebeneinander, Trennlinie verschiebbar. Funktioniert in jeder Fenstergröße des Systems (Stage Manager, Split View, geteilter Bildschirm, Falten und Drehen) ohne Verlust von Eingaben. Tastenkürzel wie am Desktop, wo sie das System frei lässt.

## Meldungen
Ehrlich, ohne fremden Dienst: Es gibt keinen Server, der Inhalte kennt, also auch keine Push-Nachricht mit Inhalt.
- **Android:** Schalter „Im Hintergrund verbunden bleiben“ startet einen Vordergrunddienst mit stiller Dauermeldung; dann kommt „Braucht dich“ sofort.
- **iOS:** Das System weckt die App nur gelegentlich. Der Schalter sagt das genau so: „iOS sieht von selbst nach, wann es passt. Das kann dauern.“
Gemeldet wird dasselbe wie am Desktop: wartet, fertig. Tippen öffnet die Sitzung. Auf dem Sperrbildschirm steht auf Wunsch nur „Eine Sitzung braucht dich“.

## Sicherheit am Gerät
Wer das Handy hat, kann am PC arbeiten. Darum: App-Sperre mit Gesicht oder Finger (an, sobald eine Verbindung „Arbeiten“ erlaubt; abschaltbar mit Hinweis), Sperre nach einstellbarer Zeit, Inhalt verdeckt im App-Umschalter. Verloren? Am PC auf „Trennen“, das wirkt sofort; so steht es auch in den Einstellungen.

## Bedienbarkeit
VoiceOver und TalkBack durchgehend: Zeilen lesen sich als ein Satz („Regeln für Absender, Postkorb, wartet auf deine Antwort, vor 4 Minuten“), das Terminal liest neue Zeilen auf Wunsch. Ziele ab 44 pt/48 dp. Kontrast nach WCAG AA in beiden Themen. Bewegung reduziert, wenn das System es will. Nichts nur durch Farbe. Haptik nur beim Senden, bei den Ziffern und bei „Braucht dich“.

## Einstellungen
Name dieses Geräts, Thema (System, Tag, Nacht), Sprache, Schriftgröße im Terminal, Meldungen, App-Sperre, Mobilfunk sparen (Vorschaubilder und Videos nur im WLAN), Zwischenspeicher leeren, Demo, Lizenzen, Version.

## Kennungen
`at.ittrail.werkbank` auf beiden Systemen. iOS und iPadOS ab 18, Android ab 10 (API 29). Name der App: Werkbank.
