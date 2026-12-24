// Benutzt die erzeugte Swift-Bindung wie eine App: Demo durchspielen, Terminal bedienen, Datei und Web-App holen, Zeiten über die Grenze messen.
// Aufruf über probe/swift.sh auf dem Mac.
import CryptoKit
import Foundation
#if canImport(Security)
import Security
#endif

var failed = 0
@MainActor func check(_ ok: Bool, _ what: String) {
    if !ok { failed += 1 }
    print(ok ? "  ja   \(what)" : "  NEIN \(what)")
}
final class Box<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: T
    init(_ v: T) { value = v }
    func with<R>(_ f: (inout T) -> R) -> R { lock.lock(); defer { lock.unlock() }; return f(&value) }
    var now: T { with { $0 } }
}
final class Ears: Watcher {
    let parts = Box<[[Part]]>([]), said = Box<[Phrase]>([]), lost = Box<[Unsent]>([])
    func changed(parts p: [Part]) { parts.with { $0.append(p) } }
    func message(kind _: MessageKind, phrase: Phrase) { said.with { $0.append(phrase) } }
    func unsent(lost u: Unsent) { lost.with { $0.append(u) } }
}
final class Screen: TermSink {
    let text = Box(""), sizes = Box<[String]>([]), resets = Box(0), end = Box(false), calls = Box(0), order = Box("")
    func reset() { resets.with { $0 += 1 }; order.with { $0 += "R" }; text.with { $0 = "" } }
    func resumed() { order.with { $0 += "W" } }
    func caughtUp() { order.with { $0 += "C" } }
    func data(bytes: Data) { calls.with { $0 += 1 }; text.with { $0 += String(decoding: bytes, as: UTF8.self) } }
    func size(cols: UInt16, rows: UInt16, mine: Bool, by: String) { sizes.with { $0.append("\(cols)x\(rows) \(mine) \(by)") } }
    func ended(code _: Int32) { end.with { $0 = true } }
    func away() { order.with { $0 += "A" } }
}
final class Steps: UploadProgress {
    let seen = Box<[UInt64]>([])
    let stopAt: Int
    init(stopAt: Int = .max) { self.stopAt = stopAt }
    func progress(sent: UInt64, total _: UInt64) -> Bool { seen.with { $0.append(sent); return $0.count < stopAt } }
}
/// Schlüssel wie im Sicherheitsspeicher eines iPhones, nur in Software
final class Safe: Identity, Vault {
    let key = P256.Signing.PrivateKey()
    let locked = Box(false)
    func publicKey() throws -> Data { key.publicKey.derRepresentation }
    func sign(data: Data) throws -> Data { try key.signature(for: data).derRepresentation }
    func cacheKey() throws -> Data { if locked.now { throw KeyError.Locked }; return Data(repeating: 7, count: 32) }
}
/// Echter Proxy und echte Werkbank aus pruefung/, auf 127.0.0.1. ask führt drüben JavaScript aus
@MainActor final class Other {
    private let p = Process(), to = Pipe(), from = Pipe()
    init() throws {
        p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        p.arguments = ["node", "target/gegenseite.mjs"]
        (p.standardInput, p.standardOutput) = (to, from)
        try p.run()
    }
    func ask(_ js: String) async -> String {
        let line = try! JSONSerialization.data(withJSONObject: ["n": 1, "js": js]) + Data("\n".utf8)
        try! to.fileHandleForWriting.write(contentsOf: line)
        let h = from.fileHandleForReading
        let reply = await Task.detached { var d = Data(); while let b = try? h.read(upToCount: 1), b != Data("\n".utf8) { d += b }; return d }.value
        let o = (try? JSONSerialization.jsonObject(with: reply)) as? [String: Any]
        if let e = o?["e"] { print("  drüben: \(e)") }
        return o?["v"] as? String ?? ""
    }
    func end() { try? to.fileHandleForWriting.close(); p.waitUntilExit() }
}
@MainActor func wait(_ seconds: Double = 8, _ yes: () -> Bool) async -> Bool {
    for _ in 0..<Int(seconds * 50) { if yes() { return true }; try? await Task.sleep(for: .milliseconds(20)) }
    return yes()
}
func key(_ e: Error) -> String { if case let Fail.Failed(phrase)? = e as? Fail { phrase.key } else { "\(e)" } }
func ms(_ f: () -> Void) -> Double {
    var all: [Double] = []
    for _ in 0..<30 { let t = DispatchTime.now().uptimeNanoseconds; f(); all.append(Double(DispatchTime.now().uptimeNanoseconds - t) / 1e6) }
    return all.sorted()[15]
}
func memory() -> Double {
    var i = task_vm_info_data_t(), n = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
    _ = withUnsafeMutablePointer(to: &i) { $0.withMemoryRebound(to: integer_t.self, capacity: Int(n)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &n) } }
    return Double(i.phys_footprint) / 1e6
}

let cache = NSTemporaryDirectory() + "wb-probe-\(UUID().uuidString)"
let ears = Ears()

print("Demo, alles da")
let c = Client.demo(lang: "de", scene: "voll", cacheDir: cache, watcher: ears)
c.start()
let board = c.board(project: nil, limit: 200)
check(c.projects().count == 17 && board.needs.count == 2 && !board.working.isEmpty, "Tafel: \(board.needs.count) brauchen dich, \(board.working.count) arbeiten, \(board.rest.count) dahinter")
let ask = board.needs[0], leit = ask.projectId
check(ask.state == .waitingPermission && ask.ptyId != nil, "Zuoberst wartet eine Freigabe mit Terminal: \(ask.title)")
let nora = c.projects().first { $0.level == .view && !$0.offline }!
check(c.rights(id: ask.id).work && !c.rights(id: nora.id).may && c.rights(id: nora.id).why?.key == "remote.farView", "Rechte je PC")
check(c.jump(query: "windm", limit: 5).sessions.first?.title == "Windmesser anbinden", "Sprungfeld findet nach Wortanfang")
check(c.counts(project: leit).assets == UInt32(c.assets(project: leit).count), "Zahlen je Projekt")

print("Terminal")
let s = Screen(), term = c.attach(pty: ask.ptyId!, sink: s, resume: false)
check(await wait { s.text.now.contains("Darf ich das ausführen?") }, "Zeigt die Frage")
check(await wait { s.order.now == "RC" }, "Sagt, wann der Verlauf zu Ende ist: \(s.order.now)")
check(s.sizes.now.first == "112x34 false Evas PC", "Größe bestimmt anfangs der PC: \(s.sizes.now.first ?? "")")
term.resize(cols: 60, rows: 20)
check(await wait { s.sizes.now.last == "112x34 false Evas PC" && s.sizes.now.count == 2 }, "Ein Wunsch allein ändert sie nicht")
term.write(bytes: Data("1".utf8))
check(await wait { s.sizes.now.last == "60x20 true " }, "Tippen übernimmt sie: \(s.sizes.now.last ?? "")")
check(await wait { s.text.now.contains("Probeseite ist fertig") }, "Nach der Freigabe geht es weiter")
check(await wait { c.session(id: ask.id)?.state == .ready }, "Die Liste zieht mit: \(c.session(id: ask.id)!.state)")
term.sendPrompt(text: "Zeile eins\nZeile \u{1b}zwei")
check(await wait { s.text.now.contains("Beispieldaten, deshalb") }, "Antwortet auf eine Nachricht")
term.sendPrompt(text: "Zwei Erlaubnisse, bitte")
check(await wait { c.session(id: ask.id)?.state == .waitingPermission }, "Fragt noch einmal")
let asked = Date(), firstYes = await term.answer(data: Data("1".utf8))
check(firstYes && s.text.now.contains("npm run versand") && Date().timeIntervalSince(asked) > 1.7 && c.session(id: ask.id)?.state == .waitingPermission, "Eine Antwort kehrt erst mit der zweiten Frage zurück")
let secondYes = await term.answer(data: Data("1".utf8))
check(secondYes, "Dann geht die nächste")
check(await wait { c.session(id: ask.id)?.state == .ready }, "Danach ist sie fertig")
let h = try await c.history(session: ask.id, before: nil)
check(h.turns.contains { $0.by == .you && $0.text == "Zeile eins\nZeile zwei" } && h.before == 0, "Steht im Verlauf, ohne Steuerzeichen")
let half = Array("ü".utf8)
term.write(bytes: Data(half[..<1])); term.write(bytes: Data(half[1...]))
check(await wait { s.text.now.contains("> ü") }, "Ein Zeichen darf auf zwei Aufrufe verteilt sein")
term.detach()
let shell = try await c.openShell(project: leit, cwd: "", command: "git status", cols: 80, rows: 24)
let s2 = Screen(), t2 = c.attach(pty: shell, sink: s2, resume: false)
check(await wait { s2.text.now.contains("modified:") }, "PowerShell führt den mitgegebenen Befehl aus")
check(await wait { c.terms(project: leit).contains { $0.id == shell && $0.kind == .shell } }, "Steht unter den offenen Terminals")
t2.write(bytes: Data("exit\r".utf8))
let office = c.projects().first { $0.root == "/srv/fuhrpark" }!
check(c.osOf(id: shell) == .windows && c.osOf(id: office.id) == .linux && c.peers().first { $0.id == office.peer }?.os == .linux, "Kennt das Betriebssystem jedes PCs")
check(await wait { s2.end.now && !c.terms(project: leit).contains { $0.id == shell } }, "exit beendet es")
let gone3 = Screen(), after = c.attach(pty: shell, sink: gone3, resume: false)
check(await wait { gone3.order.now == "A" } && !gone3.end.now, "Was es nicht mehr gibt, ist nicht da, aber nicht zu Ende")
after.detach()

print("Dateien und Web-Apps")
let picture = c.assets(project: leit).first { $0.kind == .image }!
let path = try await c.file(kind: .asset, id: picture.id, rel: nil)
check(FileManager.default.contents(atPath: path)?.prefix(2) == Data([0xff, 0xd8]) && path.hasSuffix(picture.name), "Kopie eines Bildes")
let meet = c.meetings(project: leit)[0]
var req = URLRequest(url: URL(string: c.mediaUrl(kind: .meeting, id: meet.id, rel: meet.audio[0].file))!)
req.setValue("bytes=1000-1999", forHTTPHeaderField: "Range")
let (part, answer) = try await URLSession.shared.data(for: req)
let http = answer as! HTTPURLResponse
check(http.statusCode == 206 && part.count == 1000 && http.value(forHTTPHeaderField: "content-range") == "bytes 1000-1999/20272044", "Ton in Stücken")
let html = c.assets(project: leit).first { $0.kind == .html }!, page = URL(string: c.mediaUrl(kind: .asset, id: html.id, rel: nil))!
let (_, pageHead) = try await URLSession.shared.data(from: page)
check(((pageHead as! HTTPURLResponse).value(forHTTPHeaderField: "content-security-policy") ?? "").contains("default-src 'none'"), "HTML kommt mit Regeln")
var wrong = URLRequest(url: URL(string: page.absoluteString.replacingOccurrences(of: "/\(page.pathComponents[1])/", with: "/falsch/"))!)
wrong.httpMethod = "GET"
let (_, no) = try await URLSession.shared.data(for: wrong)
check((no as! HTTPURLResponse).statusCode == 404, "Falscher Zufallswert: nichts")
let app = c.apps(project: leit)[0], local = try await c.localUrl(project: leit, url: app.url)
let (site, _) = try await URLSession.shared.data(from: URL(string: local)!)
check(local.hasPrefix("http://127.0.0.1:") && String(decoding: site, as: UTF8.self).contains("Stütze 4"), "Web-App über den Tunnel")
c.closeUrls()
do { _ = try await URLSession.shared.data(from: URL(string: local)!); check(false, "Nach closeUrls zu") } catch { check(true, "Nach closeUrls zu") }
let up = cache + "/handy.jpg"
try Data(repeating: 1, count: 300_000).write(to: URL(fileURLWithPath: up))
let steps = Steps(), there = try await c.upload(project: leit, name: "Foto: 1.jpg", path: up, progress: steps)
check(there.hasSuffix("Foto_ 1.jpg") && steps.seen.now.last == 300_000, "Hochladen mit Fortschritt: \(there)")
do { _ = try await c.upload(project: leit, name: "x.jpg", path: up, progress: Steps(stopAt: 2)); check(false, "Abbrechen") } catch { check(key(error) == "app.uploadCancelled", "Abbrechen: \(key(error))") }
do { _ = try await c.upload(project: nora.id, name: "x.jpg", path: up, progress: nil); check(false, "Nur ansehen") } catch { check(key(error) == "remote.errRight", "Nur ansehen: \(key(error))") }

let away = Ears(), gone = Client.demo(lang: "de", scene: "offline", cacheDir: cache, watcher: away)
gone.start()
// Das Terminal war schon offen, als die Leitung ging: Seine Kennung kommt aus der Szene mit Leitung
let s3 = Screen(), t3 = gone.attach(pty: ask.ptyId!, sink: s3, resume: false)
t3.write(bytes: Data("geheim".utf8))
check(await wait { away.lost.now.count == 1 }, "Ohne Leitung Getipptes wird gemeldet")
if let u = away.lost.now.first {
    check(u.id() == ask.ptyId && u.text() == "geheim" && u.chars() == 6 && !u.maybeArrived() && u.canSendAgain() && u.why().key == "remote.errOffline" && !"\(u)".contains("geheim"), "mit Grund und Text, der sich nicht von selbst ausschreibt: \(u)")
    u.sendAgain(); u.sendAgain()
    check(await wait { away.lost.now.count == 2 } && !u.canSendAgain(), "Noch einmal senden wirkt einmal")
    try? await Task.sleep(nanoseconds: 300_000_000)
    check(away.lost.now.count == 2, "und kein zweites Mal")
}
t3.detach(); gone.stop()

print("Koppeln")
let e2 = Ears(), fresh = Client.demo(lang: "en", scene: "leer", cacheDir: cache, watcher: e2)
fresh.start()
let secret = String(repeating: "A", count: 40), link = "https://werkbank-proxy.example.at/koppeln#" + secret, shut = "https://proxy.example.org/koppeln#" + secret
check(fresh.projects().isEmpty && (try? fresh.checkLink(link: link))?.proxyHost == "werkbank-proxy.example.at", "Leer, Link geprüft")
do { _ = try fresh.checkLink(link: "https://example.org/speisekarte"); check(false, "Fremder Code") } catch { check(key(error) == "app.errForeignCode", "Fremder QR-Code: \(key(error))") }
do { try await fresh.join(link: shut); check(false, "Code fehlt") } catch { check(key(error) == "remote.relayCodeNeeded" && fresh.pairing() == nil, "Koppeln über verschlossenen Proxy ohne Code: \(key(error))") }
let gate = try fresh.checkLink(link: shut).proxyHost
try fresh.setProxyCode(proxy: gate, code: "falsch-geraten")
do { try await fresh.join(link: shut); check(false, "Code falsch") } catch { check(key(error) == "remote.relayCodeWrong", "Mit falschem: \(key(error))") }
check(try fresh.checkLink(link: shut + "~D34Pvn1XZXJrc3RhdHQtNzMxOSE").hasCode, "Der Link kann den Code mitbringen")
try fresh.setProxyCode(proxy: gate, code: "hammer-und-amboss")
try await fresh.join(link: shut)
check(fresh.pairing()?.code == "318402", "Ziffern da")
fresh.confirm(same: true)
check(await wait { !fresh.projects().isEmpty && fresh.pairing() == nil }, "Verbunden mit \(fresh.peers().first?.name ?? "")")
check(e2.parts.now.contains { $0.contains(.pairing) } && e2.parts.now.count < 12, "Gemeldet in \(e2.parts.now.count) Rückrufen")
fresh.stop()

let locked = Client.demo(lang: "de", scene: "zustaende", cacheDir: cache, watcher: Ears())
let lena = locked.peers().first { $0.proxyLocked }!
check(lena.proxyError?.key == "remote.relayCodeNeeded", "Proxy verlangt einen Code")
do { try locked.setProxyCode(proxy: lena.proxy, code: "kurz"); check(false, "Zu kurzer Code") } catch { check(key(error) == "remote.errProxyCode", "Zu kurzer Code: \(key(error))") }
try locked.setProxyCode(proxy: lena.proxy, code: "falsch-geraten")
check(await wait { locked.peers().first { $0.id == lena.id }?.proxyError?.key == "remote.relayCodeWrong" }, "Falscher Code wird gemeldet")
try locked.setProxyCode(proxy: lena.proxy, code: "hammer-und-amboss")
check(await wait { locked.peers().first { $0.id == lena.id }?.status == .connected }, "Mit Code verbunden")
locked.stop()

print("Viele")
let many = Client.demo(lang: "de", scene: "viele", cacheDir: cache, watcher: ears)
let big = many.projects()[0].id
check(many.projects().count == 60 && many.sessions().count == 3000 && many.projects().reduce(0) { $0 + Int(many.counts(project: $1.id).assets) } == 5000, "60 Projekte, 3000 Sitzungen, 5000 Assets")
var before: UInt64? = nil, turns = 0, pages = 0
let long = many.sessions().first { $0.id.hasSuffix("~demo-1") }!
repeat { let h = try await many.history(session: long.id, before: before); turns += h.turns.count; pages += 1; before = h.before } while before! > 0
check(turns == 2000, "Langer Verlauf: \(turns) Nachrichten in \(pages) Stücken")
print(String(format: "  Median: alle Sitzungen %.2f ms, Tafel mit 200 %.2f ms, Projekte %.2f ms, Funde eines Projekts %.2f ms, Sprungfeld %.2f ms", ms { _ = many.sessions() }, ms { _ = many.board(project: nil, limit: 200) }, ms { _ = many.projects() }, ms { _ = many.assets(project: big) }, ms { _ = many.jump(query: "stütze", limit: 20) }))
many.start()
let calls = Ears(), load = Client.demo(lang: "de", scene: "viele", cacheDir: cache, watcher: calls)
load.start()
try await Task.sleep(for: .seconds(5))
check(calls.parts.now.count >= 3 && calls.parts.now.count <= 21, "Ständige Änderungen kommen gebündelt: \(calls.parts.now.count) in 5 s")
load.stop(); many.stop()

print("Speicher")
final class Last { weak var screen: Screen? }
let last = Last()
@MainActor func rounds(_ n: Int) async { for _ in 0..<n { let s = Screen(), t = c.attach(pty: ask.ptyId!, sink: s, resume: false); _ = await wait(2) { s.resets.now > 0 }; t.detach(); last.screen = s } }
await rounds(100)
let start = memory()
await rounds(1000)
let grown = memory() - start
check(grown < 6, String(format: "Nach 1000 Anhängen %+.1f MB (jetzt %.0f MB)", grown, memory()))
check(await wait { last.screen == nil }, "Die letzte Senke ist losgelassen")
c.stop()

print("Echte Gegenstelle")
do {
    let CODE = "Probe-Code-4711", other = try Other(), safe = Safe()
    let link = await other.ask("w.r = await w.road('\(CODE)'); w.a = await w.pc('Büro-PC', w.r, '\(CODE)'); w.a.set({ projects: [w.project('laden')], sessions: [w.session('s1', 'laden', { ptyId: 't1', live: { pid: 1, status: 'idle', where: 'hier', startedAt: 1, statusAt: 5 } })] }); w.a.term('t1', 'laden', 's1'); w.a.print('t1', 'Hallo 🙂 '); return (await w.a.hub.invite(w.ALL)).link")
    let options = Options(dataDir: cache + "/daten", cacheDir: cache + "/zwischen", deviceName: "iPhone", version: "1.0.0")
    safe.locked.with { $0 = true }
    do { _ = try Client(options: options, identity: safe, vault: safe, watcher: Ears()); check(false, "Gesperrter Speicher") } catch { check(key(error) == "app.errVault", "Gesperrter Speicher: \(key(error))") }
    safe.locked.with { $0 = false }
    var r = try Client(options: options, identity: safe, vault: safe, watcher: Ears())
    r.start()
    do { try await r.join(link: String(link.split(separator: "~")[0])); check(false, "Ohne Code") } catch { check(key(error) == "remote.relayCodeNeeded", "Ohne Zugangscode: \(key(error))") }
    try await r.join(link: link)
    let same = r.pairing()?.code ?? "-"
    var there = ""
    for _ in 0..<200 where there != same { there = await other.ask("return w.a.hub.state().pairing?.code ?? ''"); try await Task.sleep(for: .milliseconds(20)) }
    check(there == same, "Ziffern auf beiden Seiten gleich")
    r.confirm(same: true)
    _ = await other.ask("w.a.hub.confirm(true); return 'ja'")
    check(await wait { r.peers().first?.status == .connected && r.sessions().count == 1 }, "Gekoppelt, Stand ist da")
    let screen = Screen(), term = r.attach(pty: r.sessions()[0].ptyId!, sink: screen, resume: false)
    check(await wait { screen.text.now.contains("Hallo 🙂") }, "Terminal von drüben")
    term.write(bytes: Data("ja🙂".utf8))
    var typed = ""
    for _ in 0..<200 where typed != "ja🙂" { typed = await other.ask("return w.a.ptys.get('t1').typed"); try await Task.sleep(for: .milliseconds(20)) }
    check(typed == "ja🙂", "Eingabe kommt drüben an")
    term.detach()
    let id = r.device().id
    r.stop()
    r = try Client(options: options, identity: safe, vault: safe, watcher: Ears())
    check(r.sessions().count == 1 && r.device().id == id, "Nach dem Neustart steht der letzte Stand ohne Netz da")
    r.start()
    check(await wait { r.peers().first?.status == .connected }, "und verbindet sich wieder")
    r.stop()
    other.end()
} catch { check(false, "Echte Gegenstelle: \(key(error))") }
try? FileManager.default.removeItem(atPath: cache)
print(failed == 0 ? "Alles in Ordnung" : "\(failed) Fehler")
exit(failed == 0 ? 0 : 1)
