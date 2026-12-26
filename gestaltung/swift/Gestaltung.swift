// Erzeugt von bau/gestaltung.mjs aus gestaltung/gestaltung.json, nicht von Hand ändern
import SwiftUI
import UIKit

/// Farben der Werkbank, Tag und Nacht. Namen und Werte wie am Desktop (`renderer/styles.css`)
extension Color {
  /// Gehäuse: Kopf, Fuß, Tafel, Seitenleiste
  static let lack = pair(0x3E5246, 0x222C26)
  static let lackHoch = pair(0x4C6255, 0x2E3A33)
  static let lackTief = pair(0x2F4036, 0x18201B)
  static let lackLinie = pair(0x5C7265, 0x3D4A42)
  static let lackInk = pair(0xF1F4EA, 0xE4EAE1)
  static let lackInk2 = pair(0xD5DED2, 0xA9B6AC)
  /// Arbeitsfläche
  static let tisch = pair(0xF4F6F0, 0x1A211D)
  static let tisch2 = pair(0xE9EDE3, 0x232B26)
  static let tisch3 = pair(0xDDE3D6, 0x2F3932)
  static let ink = pair(0x17201B, 0xE4EAE1)
  static let ink2 = pair(0x4B584F, 0xA8B4AB)
  static let linie = pair(0xC6CFC0, 0x36413A)
  static let linie2 = pair(0x87948A, 0x728077)
  static let gruen = pair(0x1E5B41, 0x8CCBA6)
  /// Grün unter dem Finger
  static let gruenHoch = pair(0x267052, 0xA5DBBA)
  static let gruenHell = pair(0xD5E5D9, 0x2A4336)
  static let aufGruen = pair(0xFFFFFF, 0x0E2018)
  /// Gelb heißt immer und nur „braucht dich“
  static let schild = pair(0xFFD02B, 0xFFD02B)
  static let schildInk = pair(0x1C1902, 0x1C1902)
  static let schildInk2 = pair(0x4B4205, 0x4B4205)
  static let schildTief = pair(0xD9A900, 0xD9A900)
  static let schildHoch = pair(0xFFE88F, 0xFFE88F)
  /// Löschen oder Aufnahme, sonst nichts
  static let rot = pair(0xA92D20, 0xFF9284)
  static let aufRot = pair(0xFFFFFF, 0x2A0A05)
  /// Hinter dem Terminal
  static let glas = pair(0x141B17, 0x101613)
  static let glasInk = pair(0xDCE3DA, 0xDCE3DA)
  /// Rahmen bei Bedienung mit Tastatur
  static let fokus = pair(0x0B57D0, 0x9CC4FF)
  static let fokusLack = pair(0xFFFFFF, 0x9CC4FF)
  /// Lochwand, darauf bilder/lochwand.png
  static let wand = pair(0x4C6255, 0x2B362F)
  /// „Arbeitet“ auf Lack
  static let lackGruen = pair(0xA6E6BE, 0xA6E6BE)
  /// Emaille-Schild eines Geräts
  static let blech = pair(0xE3E8DF, 0xBECABE)
  static let blechInk = pair(0x17201B, 0x17201B)
  /// Verbrauch: Balken der Sitzung selbst
  static let eigen = pair(0x1E7A50, 0x4FA67A)
  /// Verbrauch: Balken der Agents. Beide auch bei Farbfehlsichtigkeit zu unterscheiden, geprüft hell und dunkel
  static let agents = pair(0x5C48A6, 0xA08CE6)

  /// Die zwölf Farben der Projektmarken, Reihenfolge wie `Project.hue`
  static let enamel: [Color] = [0xA8321F, 0xAD5210, 0x7B4F22, 0x5E6E17, 0x1F7848, 0x127274, 0x1F6FA6, 0x2A52A2, 0x5C48A6, 0x923C88, 0xB53262, 0x47525C].map { pair($0, $0) }

  private static func pair(_ day: UInt32, _ night: UInt32) -> Color {
    let d = UIColor(rgb: day), n = UIColor(rgb: night)
    return day == night ? Color(uiColor: d) : Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? n : d })
  }
}
extension UIColor {
  convenience init(rgb v: UInt32) { self.init(red: CGFloat(v >> 16 & 255) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: 1) }
}

/// Namen der Markenfarben zum Vorlesen, Reihenfolge wie `Color.enamel`
let hueKeys = ["dialogs.hueRed", "dialogs.hueOrange", "dialogs.hueBrown", "dialogs.hueOlive", "dialogs.hueGreen", "dialogs.hueTeal", "dialogs.hueLightBlue", "dialogs.hueBlue", "dialogs.hueViolet", "dialogs.hueMagenta", "dialogs.hueRaspberry", "dialogs.hueSlate"]
/// Punktfarben für PCs. Der Wert geht so an `updatePeer`; Gelb und Rot fehlen, die bedeuten hier schon etwas
let dotColors: [(hex: String, key: String)] = [("", "remote.colorNone"), ("#6DB8F2", "remote.colorBlue"), ("#5FD3C4", "remote.colorTeal"), ("#9BDB7E", "remote.colorGreen"), ("#C3A5F5", "remote.colorLilac"), ("#F59AC0", "remote.colorPink"), ("#E9A27C", "remote.colorCopper")]

/// Farben des Terminals, in beiden Themen gleich
enum TermColors {
  static let background: UInt32 = 0x141B17, foreground: UInt32 = 0xDCE3DA, cursor: UInt32 = 0xFFD02B, cursorText: UInt32 = 0x141B17, selection: UInt32 = 0x3E5A4C
  /// Schwarz bis Weiß, dann dieselben acht hell
  static let ansi: [UInt32] = [0x1E2722, 0xF08070, 0x8CCB9B, 0xE9C46A, 0x7FB2E5, 0xC9A0DC, 0x7CCBC4, 0xDCE3DA, 0x7E8C83, 0xFF9F90, 0xA9E0B5, 0xFFDE8A, 0xA5CCF3, 0xDEBDEB, 0xA0E2DC, 0xFFFFFF]
}

enum Masse {
  /// Zeichen liegen in einem Feld von 16 × 16
  static let raster: CGFloat = 16
  /// Strich der Zeichen im Raster, eckige Enden
  static let strich: CGFloat = 1.5
  /// Strich von dots, runde Enden
  static let strichPunkte: CGFloat = 2.4
  /// Kantenlänge von hammerschlag.png auf dem Schirm
  static let kachelLack: CGFloat = 384
  /// Kantenlänge von lochwand.png auf dem Schirm
  static let kachelWand: CGFloat = 28
  /// Schilder von Geräten, Tasten
  static let eckeKlein: CGFloat = 4
  /// Knöpfe und Felder
  static let ecke: CGFloat = 6
  /// Zeilen und Flächen
  static let eckeZeile: CGFloat = 7
  /// Blätter in der Arbeitsfläche
  static let eckeKarte: CGFloat = 8
  /// Gelbes Schild
  static let eckeSchild: CGFloat = 9
  /// Kleinstes Ziel für den Finger unter iOS
  static let zielIos: CGFloat = 44
  /// Kleinstes Ziel für den Finger unter Android
  static let zielAndroid: CGFloat = 48
  /// Ab dieser Breite die Aufteilung des Desktops
  static let breit: CGFloat = 700
}

/// Eigener Zeichensatz: 16er-Raster, 1,5 Strich, eckige Enden wie bei einer Gravur
enum Glyph: String, CaseIterable, Sendable {
  case search
  case plus
  case minus
  case close
  case chevron
  case down
  case up
  case bottom
  case keys
  case dots
  case board
  case sidebar
  case split
  case terminal
  case chart
  case agents
  case assets
  case apps
  case sitebin
  case links
  case contacts
  case meetings
  case plans
  case back
  case forward
  case reload
  case external
  case copy
  case star
  case trash
  case eye
  case lock
  case park
  case gear
  case doc
  case folder
  case pen
  case send
  case stop
  case flag
  case wide
  case tablet
  case phone
  case rotate
  case camera
  case region
  case bring
  case connect
  case give
  case video
  case sound
  case play
  case pause
  case keep
  case check
  case mark
  case scan
  case plates
  case wire
  case mail
  case call
  case share
  case wifi

  var d: String {
    switch self {
    case .search: "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9ZM10.4 10.4 14 14"
    case .plus: "M8 3v10M3 8h10"
    case .minus: "M3 8h10"
    case .close: "M4 4l8 8M12 4l-8 8"
    case .chevron: "M6 4l4 4-4 4"
    case .down: "M4 6l4 4 4-4"
    case .up: "M4 10l4-4 4 4"
    case .bottom: "M4 4l4 4 4-4M4 12h8"
    case .keys: "M1.5 4h13v8.5h-13zM4 6.8h.01M6.7 6.8h.01M9.3 6.8h.01M12 6.8h.01M5 9.8h6"
    case .dots: "M3.5 8h.01M8 8h.01M12.5 8h.01"
    case .board: "M2 3h12v10H2zM5.2 6.2h.01M8 6.2h.01M10.8 6.2h.01M5.2 9.8h.01M8 9.8h.01M10.8 9.8h.01"
    case .sidebar: "M2 3h12v10H2zM6 3v10"
    case .split: "M2 3h12v10H2zM8 3v10"
    case .terminal: "M2 3h12v10H2zM4.5 6l2 2-2 2M8.5 10h3"
    case .chart: "M2 13.5h12M4 11V8M8 11V3M12 11V6"
    case .agents: "M8 2v12M2.8 5l10.4 6M13.2 5 2.8 11"
    case .assets: "M2 3h12v10H2zM2 11l3.5-3.5L8 10l2.5-3L14 10.5M5.5 5.8h.01"
    case .apps: "M2 3h12v10H2zM2 6h12M7 8l3 1.7L7 11.4z"
    case .sitebin: "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2ZM2 8h12M8 2c2.4 2.2 2.4 9.8 0 12M8 2c-2.4 2.2-2.4 9.8 0 12"
    case .links: "M6.5 9.5l3-3M7 4.5l1.3-1.3a3 3 0 0 1 4.4 4.4L11.4 9M9 11.5l-1.3 1.3a3 3 0 0 1-4.4-4.4L4.6 7"
    case .contacts: "M8 2.5a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4ZM2.8 13.5c.4-2.7 2.4-4 5.2-4c2.8 0 4.8 1.3 5.2 4"
    case .meetings: "M8 2a2 2 0 0 0-2 2v4a2 2 0 0 0 4 0V4a2 2 0 0 0-2-2ZM3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2"
    case .plans: "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2ZM8 4.8V8l2.4 1.6"
    case .back: "M10 3 5 8l5 5"
    case .forward: "M6 3l5 5-5 5"
    case .reload: "M13 8a5 5 0 1 1-1.5-3.6M13 2.5V5h-2.5"
    case .external: "M9 3h4v4M13 3 7.5 8.5M11 9.5V13H3V5h3.5"
    case .copy: "M6 6h7v7H6zM10 6V3H3v7h3"
    case .star: "M8 2.2l1.7 3.7 4 .5-3 2.7.8 4L8 11.1l-3.5 2 .8-4-3-2.7 4-.5z"
    case .trash: "M3 4.5h10M6 4.5V3h4v1.5M4.2 4.5 5 13.5h6l.8-9"
    case .eye: "M1.8 8C1.8 8 4 3.8 8 3.8C12 3.8 14.2 8 14.2 8C14.2 8 12 12.2 8 12.2C4 12.2 1.8 8 1.8 8ZM8 6.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6Z"
    case .lock: "M3.5 7h9v6.5h-9zM5.5 7V5a2.5 2.5 0 0 1 5 0v2"
    case .park: "M3 2.5v11M3 3h8.5L9.5 6l2 3H3"
    case .gear: "M8 5.8a2.2 2.2 0 1 0 0 4.4 2.2 2.2 0 0 0 0-4.4ZM8 1.8v2M8 12.2v2M1.8 8h2M12.2 8h2M3.6 3.6 5 5M11 11l1.4 1.4M12.4 3.6 11 5M5 11l-1.4 1.4"
    case .doc: "M4 2h5l3 3v9H4zM9 2v3h3"
    case .folder: "M2 4h4l1.5 1.5H14V13H2z"
    case .pen: "M3 13l.7-3L11 2.8l2.2 2.2L6 12.3z"
    case .send: "M8 13V3M4 7l4-4 4 4"
    case .stop: "M4.5 4.5h7v7h-7z"
    case .flag: "M4 2v12M4 3h8l-2 2.5L12 8H4"
    case .wide: "M1.5 3.5h13v9h-13z"
    case .tablet: "M3.5 2h9v12h-9zM7.2 11.8h1.6"
    case .phone: "M5 2h6v12H5zM7.6 11.8h.8"
    case .rotate: "M2.5 5.5h5V14h-5zM7.5 2.5H10a3 3 0 0 1 3 3v4M10.8 7.6 13 9.8l2.2-2.2"
    case .camera: "M2 5h3l1-1.5h4L11 5h3v8H2zM8 7a2 2 0 1 0 0 4 2 2 0 0 0 0-4Z"
    case .region: "M2 5V2h3M11 2h3v3M14 11v3h-3M5 14H2v-3M5.5 6.5h5v3h-5z"
    case .bring: "M9.5 3H13v10H9.5M2.5 8h7M7 5.5 9.5 8 7 10.5"
    case .connect: "M1.2 5.2h3.3v5.6H1.2zM11.5 5.2h3.3v5.6h-3.3zM5.4 8h5.2"
    case .give: "M2.5 9v4.5h11V9M8 2.5V10M5 7l3 3 3-3"
    case .video: "M2 4h8.5v8H2zM10.5 7 14 5v6l-3.5-2"
    case .sound: "M3 6v4M6 4v8M9 2.5v11M12 5.5v5"
    case .play: "M5 3l8 5-8 5z"
    case .pause: "M5 3v10M11 3v10"
    case .keep: "M8 14V9M4.5 9h7L10 6.5V2.5H6v4z"
    case .check: "M3 8.5 6.5 12 13 4.5"
    case .mark: "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2ZM8 4.4a1.1 1.1 0 1 0 0 2.2 1.1 1.1 0 0 0 0-2.2Z"
    case .scan: "M2 5V2h3M11 2h3v3M14 11v3h-3M5 14H2v-3"
    case .plates: "M1.2 5.2h3.3v5.6H1.2zM11.5 5.2h3.3v5.6h-3.3z"
    case .wire: "M5.4 8h5.2"
    case .mail: "M2 4h12v8.5H2zM2.4 4.4 8 9l5.6-4.6"
    case .call: "M3 2.8h2.8l1 3-1.6 1.3c.7 1.6 2 2.9 3.7 3.7l1.3-1.6 3 1V13c-5.6.6-10.8-4.6-10.2-10.2Z"
    case .share: "M8 10V2.5M5.2 5 8 2.2 10.8 5M4.5 7.5H3V14h10V7.5h-1.5"
    case .wifi: "M2 6.5c3.4-3.2 8.6-3.2 12 0M4.3 9c2.1-2 5.3-2 7.4 0M8 11.8h.01"
    }
  }
  /// Runde statt eckiger Enden
  var round: Bool { self == .dots || self == .board }
}
