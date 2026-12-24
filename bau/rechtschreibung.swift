// Rechtschreibung von texte/{de,en} mit dem Wörterbuch von macOS. Läuft auf dem Mac: swift bau/rechtschreibung.swift
// Was es nicht kennt und trotzdem stimmt, steht in texte/woerter.txt
import AppKit

let root = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("texte")
let known = Set(try String(contentsOf: root.appendingPathComponent("woerter.txt"), encoding: .utf8).split(whereSeparator: \.isWhitespace).map(String.init))
let checker = NSSpellChecker.shared
checker.automaticallyIdentifiesLanguages = false
var strange: [String: [String]] = [:], count = 0
for (folder, language) in [("de", "de"), ("en", "en_GB")] {
    guard checker.setLanguage(language) else { print("Kein Wörterbuch für \(language)"); exit(1) }
    for file in try FileManager.default.contentsOfDirectory(at: root.appendingPathComponent(folder), includingPropertiesForKeys: nil) {
        let texts = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as! [String: Any]
        for (key, value) in texts {
            for text in (value as? String).map({ [$0] }) ?? Array((value as! [String: String]).values) {
                count += 1
                let plain = text.replacingOccurrences(of: #"\{\w+\}"#, with: " 1 ", options: .regularExpression).replacingOccurrences(of: "’", with: "'")
                var at = 0
                while true {
                    let hit = checker.checkSpelling(of: plain, startingAt: at, language: language, wrap: false, inSpellDocumentWithTag: 0, wordCount: nil)
                    guard hit.length > 0 else { break }
                    let word = (plain as NSString).substring(with: hit)
                    if !known.contains(word) { strange["\(folder) \(word)", default: []].append("\(file.deletingPathExtension().lastPathComponent).\(key)") }
                    at = hit.upperBound
                }
            }
        }
    }
}
for (word, keys) in strange.sorted(by: { $0.key < $1.key }) { print(word, "→", keys.sorted().prefix(3).joined(separator: ", ")) }
print("\(count) Sätze geprüft, \(strange.count) unbekannte Wörter")
exit(strange.isEmpty ? 0 : 1)
