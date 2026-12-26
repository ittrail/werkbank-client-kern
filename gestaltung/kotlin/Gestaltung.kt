// Erzeugt von bau/gestaltung.mjs aus gestaltung/gestaltung.json, nicht von Hand ändern
package at.ittrail.werkbank.design

/** Farben der Werkbank als 0xAARRGGBB, Tag und Nacht. Namen und Werte wie am Desktop (`renderer/styles.css`) */
object Palette {
  class Set(
    /** Gehäuse: Kopf, Fuß, Tafel, Seitenleiste */
    val lack: Long,
    val lackHoch: Long,
    val lackTief: Long,
    val lackLinie: Long,
    val lackInk: Long,
    val lackInk2: Long,
    /** Arbeitsfläche */
    val tisch: Long,
    val tisch2: Long,
    val tisch3: Long,
    val ink: Long,
    val ink2: Long,
    val linie: Long,
    val linie2: Long,
    val gruen: Long,
    /** Grün unter dem Finger */
    val gruenHoch: Long,
    val gruenHell: Long,
    val aufGruen: Long,
    /** Gelb heißt immer und nur „braucht dich“ */
    val schild: Long,
    val schildInk: Long,
    val schildInk2: Long,
    val schildTief: Long,
    val schildHoch: Long,
    /** Löschen oder Aufnahme, sonst nichts */
    val rot: Long,
    val aufRot: Long,
    /** Hinter dem Terminal */
    val glas: Long,
    val glasInk: Long,
    /** Rahmen bei Bedienung mit Tastatur */
    val fokus: Long,
    val fokusLack: Long,
    /** Lochwand, darauf bilder/lochwand.png */
    val wand: Long,
    /** „Arbeitet“ auf Lack */
    val lackGruen: Long,
    /** Emaille-Schild eines Geräts */
    val blech: Long,
    val blechInk: Long,
    /** Verbrauch: Balken der Sitzung selbst */
    val eigen: Long,
    /** Verbrauch: Balken der Agents. Beide auch bei Farbfehlsichtigkeit zu unterscheiden, geprüft hell und dunkel */
    val agents: Long,
  )
  val tag = Set(
    lack = 0xFF3E5246,
    lackHoch = 0xFF4C6255,
    lackTief = 0xFF2F4036,
    lackLinie = 0xFF5C7265,
    lackInk = 0xFFF1F4EA,
    lackInk2 = 0xFFD5DED2,
    tisch = 0xFFF4F6F0,
    tisch2 = 0xFFE9EDE3,
    tisch3 = 0xFFDDE3D6,
    ink = 0xFF17201B,
    ink2 = 0xFF4B584F,
    linie = 0xFFC6CFC0,
    linie2 = 0xFF87948A,
    gruen = 0xFF1E5B41,
    gruenHoch = 0xFF267052,
    gruenHell = 0xFFD5E5D9,
    aufGruen = 0xFFFFFFFF,
    schild = 0xFFFFD02B,
    schildInk = 0xFF1C1902,
    schildInk2 = 0xFF4B4205,
    schildTief = 0xFFD9A900,
    schildHoch = 0xFFFFE88F,
    rot = 0xFFA92D20,
    aufRot = 0xFFFFFFFF,
    glas = 0xFF141B17,
    glasInk = 0xFFDCE3DA,
    fokus = 0xFF0B57D0,
    fokusLack = 0xFFFFFFFF,
    wand = 0xFF4C6255,
    lackGruen = 0xFFA6E6BE,
    blech = 0xFFE3E8DF,
    blechInk = 0xFF17201B,
    eigen = 0xFF1E7A50,
    agents = 0xFF5C48A6,
  )
  val nacht = Set(
    lack = 0xFF222C26,
    lackHoch = 0xFF2E3A33,
    lackTief = 0xFF18201B,
    lackLinie = 0xFF3D4A42,
    lackInk = 0xFFE4EAE1,
    lackInk2 = 0xFFA9B6AC,
    tisch = 0xFF1A211D,
    tisch2 = 0xFF232B26,
    tisch3 = 0xFF2F3932,
    ink = 0xFFE4EAE1,
    ink2 = 0xFFA8B4AB,
    linie = 0xFF36413A,
    linie2 = 0xFF728077,
    gruen = 0xFF8CCBA6,
    gruenHoch = 0xFFA5DBBA,
    gruenHell = 0xFF2A4336,
    aufGruen = 0xFF0E2018,
    schild = 0xFFFFD02B,
    schildInk = 0xFF1C1902,
    schildInk2 = 0xFF4B4205,
    schildTief = 0xFFD9A900,
    schildHoch = 0xFFFFE88F,
    rot = 0xFFFF9284,
    aufRot = 0xFF2A0A05,
    glas = 0xFF101613,
    glasInk = 0xFFDCE3DA,
    fokus = 0xFF9CC4FF,
    fokusLack = 0xFF9CC4FF,
    wand = 0xFF2B362F,
    lackGruen = 0xFFA6E6BE,
    blech = 0xFFBECABE,
    blechInk = 0xFF17201B,
    eigen = 0xFF4FA67A,
    agents = 0xFFA08CE6,
  )
  /** Die zwölf Farben der Projektmarken, Reihenfolge wie `Project.hue` */
  val marken = longArrayOf(0xFFA8321F, 0xFFAD5210, 0xFF7B4F22, 0xFF5E6E17, 0xFF1F7848, 0xFF127274, 0xFF1F6FA6, 0xFF2A52A2, 0xFF5C48A6, 0xFF923C88, 0xFFB53262, 0xFF47525C)
  /** Ihre Namen zum Vorlesen */
  val markenKeys = listOf("dialogs.hueRed", "dialogs.hueOrange", "dialogs.hueBrown", "dialogs.hueOlive", "dialogs.hueGreen", "dialogs.hueTeal", "dialogs.hueLightBlue", "dialogs.hueBlue", "dialogs.hueViolet", "dialogs.hueMagenta", "dialogs.hueRaspberry", "dialogs.hueSlate")
  /** Punktfarben für PCs. Der erste Teil geht so an `updatePeer`; Gelb und Rot fehlen, die bedeuten hier schon etwas */
  val punkte = listOf("" to "remote.colorNone", "#6DB8F2" to "remote.colorBlue", "#5FD3C4" to "remote.colorTeal", "#9BDB7E" to "remote.colorGreen", "#C3A5F5" to "remote.colorLilac", "#F59AC0" to "remote.colorPink", "#E9A27C" to "remote.colorCopper")
}

/** Farben des Terminals, in beiden Themen gleich */
object TermColors {
  const val background = 0xFF141B17
  const val foreground = 0xFFDCE3DA
  const val cursor = 0xFFFFD02B
  const val cursorText = 0xFF141B17
  const val selection = 0xFF3E5A4C
  /** Schwarz bis Weiß, dann dieselben acht hell */
  val ansi = longArrayOf(0xFF1E2722, 0xFFF08070, 0xFF8CCB9B, 0xFFE9C46A, 0xFF7FB2E5, 0xFFC9A0DC, 0xFF7CCBC4, 0xFFDCE3DA, 0xFF7E8C83, 0xFFFF9F90, 0xFFA9E0B5, 0xFFFFDE8A, 0xFFA5CCF3, 0xFFDEBDEB, 0xFFA0E2DC, 0xFFFFFFFF)
}

object Masse {
  /** Zeichen liegen in einem Feld von 16 × 16 */
  const val raster = 16f
  /** Strich der Zeichen im Raster, eckige Enden */
  const val strich = 1.5f
  /** Strich von dots, runde Enden */
  const val strichPunkte = 2.4f
  /** Kantenlänge von hammerschlag.png auf dem Schirm */
  const val kachelLack = 384f
  /** Kantenlänge von lochwand.png auf dem Schirm */
  const val kachelWand = 28f
  /** Schilder von Geräten, Tasten */
  const val eckeKlein = 4f
  /** Knöpfe und Felder */
  const val ecke = 6f
  /** Zeilen und Flächen */
  const val eckeZeile = 7f
  /** Blätter in der Arbeitsfläche */
  const val eckeKarte = 8f
  /** Gelbes Schild */
  const val eckeSchild = 9f
  /** Kleinstes Ziel für den Finger unter iOS */
  const val zielIos = 44f
  /** Kleinstes Ziel für den Finger unter Android */
  const val zielAndroid = 48f
  /** Ab dieser Breite die Aufteilung des Desktops */
  const val breit = 700f
}

/** Eigener Zeichensatz: 16er-Raster, 1,5 Strich, eckige Enden wie bei einer Gravur */
object Glyphs {
  /** Runde statt eckiger Enden */
  val round = setOf("dots", "board")
  val paths: Map<String, String> = mapOf(
    "search" to "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9ZM10.4 10.4 14 14",
    "plus" to "M8 3v10M3 8h10",
    "minus" to "M3 8h10",
    "close" to "M4 4l8 8M12 4l-8 8",
    "chevron" to "M6 4l4 4-4 4",
    "down" to "M4 6l4 4 4-4",
    "up" to "M4 10l4-4 4 4",
    "bottom" to "M4 4l4 4 4-4M4 12h8",
    "keys" to "M1.5 4h13v8.5h-13zM4 6.8h.01M6.7 6.8h.01M9.3 6.8h.01M12 6.8h.01M5 9.8h6",
    "dots" to "M3.5 8h.01M8 8h.01M12.5 8h.01",
    "board" to "M2 3h12v10H2zM5.2 6.2h.01M8 6.2h.01M10.8 6.2h.01M5.2 9.8h.01M8 9.8h.01M10.8 9.8h.01",
    "sidebar" to "M2 3h12v10H2zM6 3v10",
    "split" to "M2 3h12v10H2zM8 3v10",
    "terminal" to "M2 3h12v10H2zM4.5 6l2 2-2 2M8.5 10h3",
    "chart" to "M2 13.5h12M4 11V8M8 11V3M12 11V6",
    "agents" to "M8 2v12M2.8 5l10.4 6M13.2 5 2.8 11",
    "assets" to "M2 3h12v10H2zM2 11l3.5-3.5L8 10l2.5-3L14 10.5M5.5 5.8h.01",
    "apps" to "M2 3h12v10H2zM2 6h12M7 8l3 1.7L7 11.4z",
    "sitebin" to "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2ZM2 8h12M8 2c2.4 2.2 2.4 9.8 0 12M8 2c-2.4 2.2-2.4 9.8 0 12",
    "links" to "M6.5 9.5l3-3M7 4.5l1.3-1.3a3 3 0 0 1 4.4 4.4L11.4 9M9 11.5l-1.3 1.3a3 3 0 0 1-4.4-4.4L4.6 7",
    "contacts" to "M8 2.5a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4ZM2.8 13.5c.4-2.7 2.4-4 5.2-4c2.8 0 4.8 1.3 5.2 4",
    "meetings" to "M8 2a2 2 0 0 0-2 2v4a2 2 0 0 0 4 0V4a2 2 0 0 0-2-2ZM3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2",
    "plans" to "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2ZM8 4.8V8l2.4 1.6",
    "back" to "M10 3 5 8l5 5",
    "forward" to "M6 3l5 5-5 5",
    "reload" to "M13 8a5 5 0 1 1-1.5-3.6M13 2.5V5h-2.5",
    "external" to "M9 3h4v4M13 3 7.5 8.5M11 9.5V13H3V5h3.5",
    "copy" to "M6 6h7v7H6zM10 6V3H3v7h3",
    "star" to "M8 2.2l1.7 3.7 4 .5-3 2.7.8 4L8 11.1l-3.5 2 .8-4-3-2.7 4-.5z",
    "trash" to "M3 4.5h10M6 4.5V3h4v1.5M4.2 4.5 5 13.5h6l.8-9",
    "eye" to "M1.8 8C1.8 8 4 3.8 8 3.8C12 3.8 14.2 8 14.2 8C14.2 8 12 12.2 8 12.2C4 12.2 1.8 8 1.8 8ZM8 6.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6Z",
    "lock" to "M3.5 7h9v6.5h-9zM5.5 7V5a2.5 2.5 0 0 1 5 0v2",
    "park" to "M3 2.5v11M3 3h8.5L9.5 6l2 3H3",
    "gear" to "M8 5.8a2.2 2.2 0 1 0 0 4.4 2.2 2.2 0 0 0 0-4.4ZM8 1.8v2M8 12.2v2M1.8 8h2M12.2 8h2M3.6 3.6 5 5M11 11l1.4 1.4M12.4 3.6 11 5M5 11l-1.4 1.4",
    "doc" to "M4 2h5l3 3v9H4zM9 2v3h3",
    "folder" to "M2 4h4l1.5 1.5H14V13H2z",
    "pen" to "M3 13l.7-3L11 2.8l2.2 2.2L6 12.3z",
    "send" to "M8 13V3M4 7l4-4 4 4",
    "stop" to "M4.5 4.5h7v7h-7z",
    "flag" to "M4 2v12M4 3h8l-2 2.5L12 8H4",
    "wide" to "M1.5 3.5h13v9h-13z",
    "tablet" to "M3.5 2h9v12h-9zM7.2 11.8h1.6",
    "phone" to "M5 2h6v12H5zM7.6 11.8h.8",
    "rotate" to "M2.5 5.5h5V14h-5zM7.5 2.5H10a3 3 0 0 1 3 3v4M10.8 7.6 13 9.8l2.2-2.2",
    "camera" to "M2 5h3l1-1.5h4L11 5h3v8H2zM8 7a2 2 0 1 0 0 4 2 2 0 0 0 0-4Z",
    "region" to "M2 5V2h3M11 2h3v3M14 11v3h-3M5 14H2v-3M5.5 6.5h5v3h-5z",
    "bring" to "M9.5 3H13v10H9.5M2.5 8h7M7 5.5 9.5 8 7 10.5",
    "connect" to "M1.2 5.2h3.3v5.6H1.2zM11.5 5.2h3.3v5.6h-3.3zM5.4 8h5.2",
    "give" to "M2.5 9v4.5h11V9M8 2.5V10M5 7l3 3 3-3",
    "video" to "M2 4h8.5v8H2zM10.5 7 14 5v6l-3.5-2",
    "sound" to "M3 6v4M6 4v8M9 2.5v11M12 5.5v5",
    "play" to "M5 3l8 5-8 5z",
    "pause" to "M5 3v10M11 3v10",
    "keep" to "M8 14V9M4.5 9h7L10 6.5V2.5H6v4z",
    "check" to "M3 8.5 6.5 12 13 4.5",
    "mark" to "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2ZM8 4.4a1.1 1.1 0 1 0 0 2.2 1.1 1.1 0 0 0 0-2.2Z",
    "scan" to "M2 5V2h3M11 2h3v3M14 11v3h-3M5 14H2v-3",
    "plates" to "M1.2 5.2h3.3v5.6H1.2zM11.5 5.2h3.3v5.6h-3.3z",
    "wire" to "M5.4 8h5.2",
    "mail" to "M2 4h12v8.5H2zM2.4 4.4 8 9l5.6-4.6",
    "call" to "M3 2.8h2.8l1 3-1.6 1.3c.7 1.6 2 2.9 3.7 3.7l1.3-1.6 3 1V13c-5.6.6-10.8-4.6-10.2-10.2Z",
    "share" to "M8 10V2.5M5.2 5 8 2.2 10.8 5M4.5 7.5H3V14h10V7.5h-1.5",
    "wifi" to "M2 6.5c3.4-3.2 8.6-3.2 12 0M4.3 9c2.1-2 5.3-2 7.4 0M8 11.8h.01",
  )
}
