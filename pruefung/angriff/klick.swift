// Sicherheitsprüfung: Gilt ein Klick, den ein Skript auslöst, in WebKit als `linkActivated`? Dann öffnet eine HTML-Datei vom PC in der iOS-App von selbst Safari.
// Die Regeln im Kopf sind die aus kern/src/local.rs. Aufruf auf dem Mac: swiftc -o /tmp/klick pruefung/angriff/klick.swift && /tmp/klick
import Network
import WebKit

let rules = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'; frame-ancestors 'none'; sandbox allow-scripts"
let tricks = [
  "a.click()": "const a = document.createElement('a'); a.href = 'https://boese.example/?klick'; document.body.append(a); a.click()",
  "dispatchEvent": "const a = document.createElement('a'); a.href = 'https://boese.example/?ereignis'; document.body.append(a); a.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))",
  "target=_blank": "const a = document.createElement('a'); a.href = 'https://boese.example/?neu'; a.target = '_blank'; document.body.append(a); a.click()",
  "location": "location = 'https://boese.example/?ort'",
]
/// Ein Webserver für genau eine Seite
func serve(_ html: String, ready: @escaping @Sendable (UInt16) -> Void) -> NWListener {
  let p = NWParameters.tcp; p.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
  let l = try! NWListener(using: p)
  l.newConnectionHandler = { c in
    c.start(queue: .main)
    c.receive(minimumIncompleteLength: 1, maximumLength: 65536) { _, _, _, _ in
      c.send(content: "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-security-policy: \(rules)\r\ncontent-length: \(html.utf8.count)\r\nconnection: close\r\n\r\n\(html)".data(using: .utf8), completion: .contentProcessed { _ in c.cancel() })
    }
  }
  l.stateUpdateHandler = { if case .ready = $0 { ready(l.port!.rawValue) } }
  l.start(queue: .main)
  return l
}
@MainActor final class Guard: NSObject, WKNavigationDelegate {
  var url = "", seen: [String] = []
  /// Wie `SealedWeb.Guard` in der iOS-App; statt Safari zu öffnen, wird hier nur notiert
  func webView(_ w: WKWebView, decidePolicyFor a: WKNavigationAction) async -> WKNavigationActionPolicy {
    let to = a.request.url?.absoluteString ?? ""
    if to.hasPrefix(url) || to.hasPrefix("about:") { return .allow }
    seen.append(a.navigationType == .linkActivated ? "ÖFFNET SAFARI: \(to)" : "gesperrt (\(a.navigationType.rawValue)): \(to)")
    return .cancel
  }
}
@MainActor func run() async {
  var open = 0
  for (name, js) in tricks.sorted(by: { $0.key < $1.key }) {
    var l: NWListener?
    let port = await withCheckedContinuation { c in l = serve("<!doctype html><meta charset=utf-8><body>Bericht<script>\(js)</script>") { c.resume(returning: $0) } }
    let c = WKWebViewConfiguration(); c.websiteDataStore = .nonPersistent()
    let v = WKWebView(frame: .init(x: 0, y: 0, width: 300, height: 300), configuration: c), g = Guard()
    g.url = "http://127.0.0.1:\(port)/"; v.navigationDelegate = g
    v.load(URLRequest(url: URL(string: g.url)!))
    try? await Task.sleep(for: .seconds(2))
    print("\(name): \(g.seen.isEmpty ? "nichts" : g.seen.joined(separator: ", "))")
    if g.seen.contains(where: { $0.hasPrefix("ÖFFNET") }) { open += 1 }
    l?.cancel()
  }
  print(open > 0 ? "OFFEN: \(open) Wege öffnen Safari, ohne dass jemand tippt" : "dicht")
  exit(open > 0 ? 1 : 0)
}
NSApplication.shared.setActivationPolicy(.prohibited)
Task { await run() }
NSApplication.shared.run()
