//! Angriffe auf den Kern oberhalb der Leitung. Jeder Test verlangt das sichere Verhalten.
use super::*;
use crate::{engine::{Body, Hold, Origin, Pipe}, rt::Fut, term::Op};
use std::{io::{Read, Write}, net::{TcpListener, TcpStream}, pin::Pin, sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed}, task::{Context, Poll}};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, time::timeout};

const KEY: &str = "abcdefghij";
fn tag(x: &str) -> String { l::with_peer(KEY, x) }

/// Eine Leitung, hinter der der Angreifer sitzt
#[derive(Default)]
struct Fake { /** die zuletzt angehängte Senke */ ear: Mutex<Option<Arc<dyn l::TermSink>>>, /** was aus der nächsten Antwort wird; sonst ist sie quittiert */ acked: Mutex<Option<l::Fail>>, /** solange das jemand hält, kommt vom PC nichts zurück */ road: Arc<tokio::sync::Mutex<()>>, cut: AtomicBool, state: Mutex<Arc<State>>, status: Mutex<Option<l::PeerStatus>>, /** was bei der Web-App drüben ankommt */ heard: Arc<Mutex<String>>, dials: AtomicUsize, size: AtomicU32, /** solange das jemand hält, fehlt die Leitung */ gap: Arc<tokio::sync::Mutex<()>>, ends: Arc<Ends>, typed: Mutex<Vec<String>>, /** Antwort auf den nächsten Auftrag, sonst „abgeschickt“ */ says: Mutex<Option<l::Result<l::Submitted>>>, /** Getipptes kommt nicht an */ lost: AtomicBool, called: Arc<Mutex<Vec<&'static str>>>, /** offene Terminals, wie der PC sie auf Nachfrage nennt */ terms: Mutex<Value>, /** Antwort auf das Öffnen einer Sitzung */ opened: Mutex<Value> }
/// Wie es mit den Verbindungen zur Web-App steht: so viele sind offen, so viele haben ihre Anfrage ordentlich beendet statt sie abzubrechen
#[derive(Default)]
struct Ends { live: AtomicUsize, closed: AtomicUsize }
struct Near(tokio::io::DuplexStream, Arc<Ends>);
impl Drop for Near { fn drop(&mut self) { self.1.live.fetch_sub(1, Relaxed); } }
impl tokio::io::AsyncRead for Near {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &mut tokio::io::ReadBuf<'_>) -> Poll<std::io::Result<()>> { Pin::new(&mut self.0).poll_read(cx, b) }
}
impl tokio::io::AsyncWrite for Near {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> { Pin::new(&mut self.0).poll_write(cx, b) }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> { Pin::new(&mut self.0).poll_flush(cx) }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> { self.1.closed.fetch_add(1, Relaxed); Pin::new(&mut self.0).poll_shutdown(cx) }
}
impl Engine for Fake {
    fn start(&self) {}
    fn pause(&self) {}
    fn resume(&self) {}
    fn settled(&self) -> bool { true }
    fn network_changed(&self) {}
    fn close(&self) {}
    fn state(&self) -> Arc<State> { lock(&self.state).clone() }
    fn peers(&self) -> Vec<l::PeerInfo> {
        vec![l::PeerInfo { id: KEY.repeat(6)[..52].into(), key: KEY.into(), name: "Büro".into(), color: String::new(), status: lock(&self.status).unwrap_or(l::PeerStatus::Connected), since: 0, last_seen: 0, proxy: String::new(), proxy_error: None, proxy_locked: false, granted: Some(l::Granted { projects: l::Shared::All, level: l::Level::Work, limits: None }), can: vec!["plan".into()], version: String::new(), said_removed: false, os: l::Os::Windows, indexing: 1.0 }]
    }
    fn pairing(&self) -> Option<l::Pairing> { None }
    fn device(&self) -> l::DeviceInfo { l::DeviceInfo { id: String::new(), name: String::new() } }
    fn check_link(&self, _: &str) -> l::Result<l::LinkInfo> { unreachable!() }
    fn join(&self, _: String) -> Fut<l::Result<()>> { unreachable!() }
    fn confirm(&self, _: bool) {}
    fn cancel_pairing(&self) {}
    fn update_peer(&self, _: &str, _: Option<&str>, _: Option<&str>) {}
    fn remove_peer(&self, _: &str) {}
    fn set_device_name(&self, _: &str) -> l::Result<()> { Ok(()) }
    fn set_proxy_code(&self, _: &str, _: &str) -> l::Result<()> { Ok(()) }
    fn call(&self, method: &'static str, _: Value) -> Fut<l::Result<Value>> {
        let (gap, called, terms, opened) = (self.gap.clone(), self.called.clone(), lock(&self.terms).clone(), lock(&self.opened).clone());
        Box::pin(async move { drop(gap.lock().await); lock(&called).push(method); Ok(match method { "terms" if terms.is_array() => terms, "openSession" => opened, _ => json!([]) }) })
    }
    fn write(&self, pty: &str, data: &str) -> Fut<bool> {
        lock(&self.typed).push(format!("{pty} {data}"));
        let (gap, lost) = (self.gap.clone(), self.lost.load(Relaxed));
        Box::pin(async move { drop(gap.lock().await); !lost })
    }
    fn submit(&self, pty: &str, text: &str) -> Fut<l::Result<l::Submitted>> {
        lock(&self.typed).push(format!("{pty} Auftrag „{text}“"));
        let (gap, says) = (self.gap.clone(), lock(&self.says).take());
        Box::pin(async move { drop(gap.lock().await); says.unwrap_or(Ok(l::Submitted::Sent)) })
    }
    fn answer(&self, pty: &str, data: &str, seen: &str) -> Fut<l::Result<std::time::Instant>> {
        lock(&self.typed).push(format!("{pty} Antwort „{}“{seen}", data.escape_debug()));
        let (gap, fails) = (self.gap.clone(), lock(&self.acked).take());
        Box::pin(async move { drop(gap.lock().await); fails.map_or_else(|| Ok(std::time::Instant::now()), Err) })
    }
    fn echo(&self, _: &str) -> Fut<l::Result<()>> {
        let (road, cut) = (self.road.clone(), self.cut.load(Relaxed));
        Box::pin(async move { drop(road.lock().await); if cut { Err(l::Msg::new("remote.errLost").into()) } else { Ok(()) } })
    }
    fn resize(&self, _: &str, _: u16, _: u16) {}
    fn viewing(&self, _: &[String], _: &str) {}
    fn attach(&self, _: &str, sink: Arc<dyn l::TermSink>, _: bool) -> Hold { *lock(&self.ear) = Some(sink); Hold::Demo(crate::demo_term::nobody(None)) }
    fn file(&self, _: l::FileKind, _: String, _: Option<String>, _: Option<String>) -> Fut<l::Result<Body>> {
        let n = self.size.load(Relaxed) as usize;
        Box::pin(async move { Ok(Body { status: 200, mime: "image/jpeg".into(), length: n as u64, range: None, from: Origin::Here(vec![7; n]) }) })
    }
    fn upload(&self, _: String, _: String, _: PathBuf, _: u64, _: Sent) -> Fut<l::Result<String>> { unreachable!() }
    /// Ein kleiner Webserver, der auf jede Anfrage antwortet und die Verbindung offen hält, auch wenn er schließen soll. Unter /ws schaltet er um und wirft zurück, was kommt, unter /stumm antwortet er nie
    fn tcp(&self, _: String, _: u16) -> Fut<l::Result<Box<dyn Pipe>>> {
        self.dials.fetch_add(1, Relaxed);
        let (heard, gap, ends) = (self.heard.clone(), self.gap.clone(), self.ends.clone());
        Box::pin(async move {
            drop(gap.lock().await);
            let (near, mut far) = tokio::io::duplex(64 * 1024);
            tokio::spawn(async move {
                let mut b = [0; 4096];
                while let Ok(n) = far.read(&mut b).await {
                    if n == 0 { return; }
                    let said = String::from_utf8_lossy(&b[..n]).into_owned();
                    lock(&heard).push_str(&said);
                    if said.starts_with("GET /ws ") {
                        let _ = far.write_all(b"HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: upgrade\r\n\r\nok").await;
                        let (mut from, mut to) = tokio::io::split(far);
                        let _ = tokio::io::copy(&mut from, &mut to).await;
                        return;
                    }
                    if said.starts_with("POST /stumm ") {
                        while let Ok(n @ 1..) = far.read(&mut b).await { lock(&heard).push_str(&String::from_utf8_lossy(&b[..n])); }
                        return;
                    }
                    if said.starts_with("POST /zu-gross ") {
                        let _ = far.write_all(b"HTTP/1.1 413 Content Too Large\r\ncontent-length: 2\r\n\r\nok").await;
                        return;
                    }
                    let _ = far.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok").await;
                }
            });
            ends.live.fetch_add(1, Relaxed);
            Ok(Box::new(Near(near, ends)) as Box<dyn Pipe>)
        })
    }
}
#[derive(Default)]
struct Watch { changes: AtomicUsize, broken: AtomicUsize, unsent: Mutex<Vec<Arc<Unsent>>> }
impl Watcher for Watch {
    fn changed(&self, _: Vec<Part>) { assert!(self.broken.try_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_err(), "Fehler in der App"); self.changes.fetch_add(1, Relaxed); }
    fn message(&self, _: MessageKind, _: Phrase) {}
    fn unsent(&self, lost: Arc<Unsent>) { lock(&self.unsent).push(lost); }
}
fn core() -> (Arc<Core>, Arc<Fake>, Arc<Watch>, Ears, PathBuf) {
    let (fake, watch, ears, dir) = (Arc::new(Fake::default()), Arc::new(Watch::default()), Ears::default(), std::env::temp_dir().join(format!("wb-angriff-{}", crate::random_hex(6))));
    let state = json!({ "projects": [{ "id": tag("p"), "name": "P", "root": "C:\\p", "dirs": [], "hue": 1, "mark": "P", "pinned": false, "hidden": false, "lastActivity": 1 }], "sessions": [], "links": [], "sitebin": [], "contacts": [], "scripts": [], "meetings": [],
        "assets": [{ "id": tag("a"), "projectId": tag("p"), "name": "bild.jpg", "path": "", "kind": "image", "by": "du", "at": 1, "size": 1000 }],
        "apps": [{ "id": tag("w"), "projectId": tag("p"), "port": 3000, "url": "http://localhost:3000/", "title": "", "process": "" }] });
    *lock(&fake.state) = Arc::new(serde_json::from_value(state).unwrap());
    let core = Core::new(fake.clone(), &ears, watch.clone(), dir.clone());
    (core, fake, watch, ears, dir)
}
fn port_of(url: &str) -> u16 { url.split("://").nth(1).unwrap().split('/').next().unwrap().rsplit(':').next().unwrap().parse().unwrap() }
/// Schickt Text und liest, was binnen kurzem zurückkommt
fn talk(c: &mut TcpStream, text: &str) -> String {
    c.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let _ = c.write_all(text.as_bytes());
    let (mut out, mut b) = (Vec::new(), [0; 4096]);
    while let Ok(n) = c.read(&mut b) { if n == 0 { break; } out.extend_from_slice(&b[..n]); if out.ends_with(b"ok") { break; } }
    String::from_utf8_lossy(&out).into_owned()
}
fn open(port: u16) -> TcpStream { TcpStream::connect(("127.0.0.1", port)).unwrap() }

/* ---------------------------------------------------------------- Server auf 127.0.0.1 */

fn app(core: &Arc<Core>) -> u16 { port_of(&rt().block_on(core.local.app_url(&tag("p"), "http://localhost:3000/", &Rights { online: true, may: true, work: true, plan: true, pc: String::new(), why: None })).unwrap_or_else(|_| panic!("keine Adresse"))) }

/// Browser halten Verbindungen offen: Wer zuerst die Seite aufruft (das darf er), redete danach ungeprüft mit. Der Server hier schließt nicht einmal, wenn er soll
#[test]
fn zweite_anfrage_kommt_nicht_durch() {
    let (core, fake, ..) = core();
    let port = app(&core);
    let evil = "POST /loeschen HTTP/1.1\r\nHost: boese.example\r\nOrigin: https://boese.example\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors\r\nContent-Length: 0\r\n\r\n";
    assert!(talk(&mut open(port), evil).starts_with("HTTP/1.1 403"), "allein kommt sie nicht durch");
    assert_eq!(*lock(&fake.heard), "");
    let mut c = open(port);
    assert!(talk(&mut c, &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: iframe\r\n\r\n")).contains("200 OK"));
    let second = talk(&mut c, evil);
    let heard = lock(&fake.heard).clone();
    println!("zweite Anfrage auf derselben Verbindung: {:?}; beim PC kam an: {}", second.lines().next(), heard.contains("POST /loeschen"));
    core.local.close();
    assert!(!heard.contains("/loeschen"), "die Anfrage einer fremden Seite kam durch");
}
/// Zwei Anfragen auf einmal, und Köpfe, die zwei Programme verschieden lesen könnten: Im Inhalt der einen steckte sonst die andere
#[test]
fn eine_verbindung_traegt_eine_anfrage() {
    let (core, fake, ..) = core();
    let port = app(&core);
    let h = format!("Host: 127.0.0.1:{port}\r\n");
    let evil = "POST /loeschen HTTP/1.1\r\nHost: boese.example\r\nContent-Length: 0\r\n\r\n";
    for (head, status) in [
        ("GET / HTTP/1.1\r\nHOST\r\n", 400), ("POST / HTTP/1.1\r\nHOSTContent-Length: 3\r\n\r\nabc", 400), ("GET /ws HTTP/1.1\r\nHOSTUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n", 400),
        ("POST / HTTP/1.1\r\nHOSTTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", 411), ("POST / HTTP/1.1\r\nHOSTContent-Length: 200\r\ntransfer-encoding:\tchunked\r\n\r\n0\r\n\r\n", 411),
        ("POST / HTTP/1.1\r\nHOSTContent-Length: 200\r\nContent-Length: 0\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTContent-Length: 200, 0\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTContent-Length: +200\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTContent-Length: 0x99\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTContent-Length:\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTContent-Length: 99999999999999999999\r\n\r\n", 400),
        ("POST / HTTP/1.1\r\nHOSTContent-Length : 200\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTX: a\r\n Content-Length: 200\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTX: a\nContent-Length: 200\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTX: a\rContent-Length: 200\r\n\r\n", 400), ("POST / HTTP/1.1\r\nHOSTTransfer-Encoding\0: chunked\r\n\r\n", 400),
        ("GET / HTTP/1.1\r\nHOSTHost : boese.example\r\n\r\n", 400), ("GET / x HTTP/1.1\r\nHOST\r\n", 400), ("GET /\r\nHOST\r\n", 400), ("GET / HTTP/2.0\r\nHOST\r\n", 400),
    ] {
        let r = talk(&mut open(port), &(head.replace("HOST", &h) + evil));
        assert!(r.starts_with(&format!("HTTP/1.1 {status} ")), "{head:?} → {r:?}");
    }
    assert_eq!((lock(&fake.heard).as_str(), fake.dials.load(Relaxed)), ("", 0));
    // In mehreren Stücken, die zweite Anfrage gleich hinter dem letzten Byte der ersten
    let mut c = open(port);
    assert_eq!(talk(&mut c, &format!("POST /gut HTTP/1.1\r\n{h}Content-Length: 6\r\n\r\nabc")).matches("200 OK").count(), 1);
    talk(&mut c, &format!("def{evil}"));
    std::thread::sleep(Duration::from_millis(100));
    let heard = lock(&fake.heard).clone();
    core.local.close();
    assert!(heard.starts_with("POST /gut ") && heard.ends_with("\r\n\r\nabcdef"), "{heard}");
}
/// Wie lange eine Verbindung lebt, entscheidet der Kern und nicht, wer sie aufmacht. Alles andere kommt Byte für Byte an
#[test]
fn connection_setzt_der_kern() {
    let (core, fake, ..) = core();
    let port = app(&core);
    let h = format!("Host: 127.0.0.1:{port}\r\n");
    let ask = |head: String| { lock(&fake.heard).clear(); assert!(talk(&mut open(port), &head).ends_with("ok")); lock(&fake.heard).clone() };
    let plain = format!("GET /a?b=ü HTTP/1.1\r\n{h}Cookie: a=ä\r\nConnection: close\r\n\r\n");
    for own in ["", "Connection: keep-alive\r\n", "connection: Keep-Alive\r\nKeep-Alive: timeout=99\r\nCONNECTION: x\r\n", "Proxy-Connection: keep-alive\r\n", "Connection: Upgrade, HTTP2-Settings\r\nUpgrade: h2c\r\n", "Upgrade: websocket\r\n"] {
        assert_eq!(ask(format!("GET /a?b=ü HTTP/1.1\r\n{h}{own}Cookie: a=ä\r\n\r\n")), plain, "{own:?}");
    }
    // Der Host ist geprüft: Wer ihn über Connection wegnehmen lassen will, erreicht nichts
    assert_eq!(ask(format!("GET /a?b=ü HTTP/1.1\r\n{h}Connection: close, Host\r\nCookie: a=ä\r\n\r\n")), plain);
    core.local.close();
}
/// Lehnt der Server mitten im Hochladen ab und schließt, sieht der Browser die Antwort und keinen Abriss
#[test]
fn ablehnung_mitten_im_hochladen_kommt_an() {
    let (core, ..) = core();
    let port = app(&core);
    for _ in 0..10 {
        let r = talk(&mut open(port), &format!("POST /zu-gross HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 3000000\r\n\r\n{}", "x".repeat(3_000_000)));
        assert!(r.starts_with("HTTP/1.1 413"), "{r:?}");
    }
    core.local.close();
}
fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..200 { if f() { return; } std::thread::sleep(Duration::from_millis(10)); }
    panic!("nach 2 s noch nicht: {what}");
}
/// Fehlt die Leitung, wartet eine Anfrage darauf. Gibt der Browser inzwischen auf, geht sie nicht verspätet hinaus: Sie könnte etwas bestellen oder löschen, was niemand mehr will oder was der Mensch schon ein zweites Mal geschickt hat
#[test]
fn aufgegebenes_geht_nicht_verspaetet_hinaus() {
    let (core, fake, ..) = core();
    let port = app(&core);
    let ask = |more: &str| format!("POST /spaet HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}");
    for (what, send) in [
        ("ohne Inhalt", ask("\r\n")), ("mit Inhalt", ask("Content-Length: 6\r\n\r\nabcdef")), ("mit halbem Inhalt", ask("Content-Length: 6\r\n\r\nabc")),
        ("mit 20 KB", ask(&format!("Content-Length: 20000\r\n\r\n{}", "x".repeat(20_000)))),
        ("WebSocket", ask("Connection: Upgrade\r\nUpgrade: websocket\r\n\r\n").replace("POST", "GET")), ("TLS", "\x16\x03\x01\0\x05hallo".into()),
    ] {
        let (gap, dials) = (fake.gap.clone().blocking_lock_owned(), fake.dials.load(Relaxed));
        let mut c = open(port);
        c.write_all(send.as_bytes()).unwrap();
        until("wartet auf die Leitung", || fake.dials.load(Relaxed) > dials);
        std::thread::sleep(Duration::from_millis(50));
        drop(c);
        std::thread::sleep(Duration::from_millis(200));
        drop(gap);
        std::thread::sleep(Duration::from_millis(200));
        let heard = lock(&fake.heard).len();
        assert_eq!((heard, fake.ends.live.load(Relaxed)), (0, 0), "{what}: {heard} Byte kamen beim PC an");
    }
    // Größeres füllt den Anschluss ganz, auf Android schon mit 100 KB. Dass der Browser weg ist, zeigt sich dann erst beim Lesen; ganz ankommen darf es trotzdem nicht
    let mut hidden = 0;
    for kb in [100, 200].into_iter().chain((400..3000).step_by(200)) {
        lock(&fake.heard).clear();
        let gap = fake.gap.clone().blocking_lock_owned();
        let mut c = open(port);
        c.set_write_timeout(Some(Duration::from_millis(300))).unwrap();
        let send = ask(&format!("Content-Length: {}\r\n\r\n{}", kb * 1000, "x".repeat(kb * 1000))).replace("/spaet", "/stumm");
        let fits = c.write_all(send.as_bytes()).is_ok();
        drop(c);
        std::thread::sleep(Duration::from_millis(100));
        drop(gap);
        std::thread::sleep(Duration::from_millis(200));
        let heard = lock(&fake.heard).len();
        println!("{kb} KB, ganz abgeschickt: {fits}, angekommen: {heard} Byte");
        assert!(heard < send.len() - 1000, "{kb} KB kamen ganz an");
        assert_eq!((fake.ends.live.load(Relaxed), fake.ends.closed.load(Relaxed)), (0, 0));
        hidden += usize::from(fits && heard > 0);
    }
    println!("{hidden}-mal war das Ende hinter dem Inhalt verborgen");
    lock(&fake.heard).clear();
    // Wer wartet, kommt an, auch wenn der Inhalt erst inzwischen eintrifft
    let gap = fake.gap.clone().blocking_lock_owned();
    let mut c = open(port);
    c.write_all(ask("Content-Length: 6\r\n\r\nabc").as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    c.write_all(b"def").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    drop(gap);
    assert!(talk(&mut c, "").ends_with("ok"));
    until("die ganze Anfrage", || lock(&fake.heard).ends_with("\r\n\r\nabcdef"));
    core.local.close();
}
/// Legt der Browser mitten in der Anfrage auf, darf sie drüben nicht aussehen, als wäre sie zu Ende. Und wartet niemand mehr auf die Antwort, wird der Platz drüben frei, auch wenn der Server nie antwortet
#[test]
fn aufgelegt_ist_abgebrochen() {
    let (core, fake, ..) = core();
    let port = app(&core);
    for (what, body, reset) in [("halber Inhalt", "abc", false), ("ganze Anfrage", "abcdef", false), ("halber Inhalt, abgerissen", "abc", true), ("ganze Anfrage, abgerissen", "abcdef", true)] {
        lock(&fake.heard).clear();
        let mut c = open(port);
        c.write_all(format!("POST /stumm HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 6\r\n\r\n{body}").as_bytes()).unwrap();
        until("Anfrage drüben", || lock(&fake.heard).starts_with("POST /stumm "));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fake.ends.live.load(Relaxed), 1);
        if reset { let _in = rt().enter(); c.set_nonblocking(true).unwrap(); tokio::net::TcpStream::from_std(c).unwrap().set_zero_linger().unwrap(); } else { drop(c); }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!((fake.ends.live.load(Relaxed), fake.ends.closed.load(Relaxed)), (0, 0), "{what}: noch offen, ordentlich beendet");
    }
    core.local.close();
}
/// WebSockets, etwa vom Neuladen der Entwicklungsserver: Nach dem Umschalten gehört die Leitung den beiden. Schaltet der Server nicht um, bleibt es bei der einen Anfrage
#[test]
fn websocket_nur_nach_dem_umschalten() {
    let (core, fake, ..) = core();
    let port = app(&core);
    let ask = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nConnection: keep-alive, Upgrade\r\nUpgrade: WebSocket\r\nSec-WebSocket-Version: 13\r\n\r\n");
    let mut c = open(port);
    assert!(talk(&mut c, &ask("/ws")).starts_with("HTTP/1.1 101"));
    assert!(lock(&fake.heard).ends_with("\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"));
    for n in 0..3 { assert_eq!(talk(&mut c, &format!("Nachricht {n} ok")), format!("Nachricht {n} ok")); }
    let mut c = open(port);
    assert!(talk(&mut c, &ask("/")).starts_with("HTTP/1.1 200"));
    talk(&mut c, "POST /loeschen HTTP/1.1\r\nHost: boese.example\r\n\r\n");
    std::thread::sleep(Duration::from_millis(100));
    core.local.close();
    assert!(!lock(&fake.heard).contains("/loeschen"));
}
/// Was der Prüfung der ersten Anfrage entgehen könnte
#[test]
fn erste_anfrage_ist_dicht() {
    let (core, fake, ..) = core();
    let port = app(&core);
    let h = format!("Host: 127.0.0.1:{port}\r\n");
    for bad in [
        "GET / HTTP/1.1\r\nHost: boese.example\r\n\r\n".into(), format!("GET / HTTP/1.1\r\nHost: boese.example:{port}\r\n\r\n"), format!("GET / HTTP/1.1\r\n{h}Host: boese.example\r\n\r\n"), format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}.boese.example\r\n\r\n"),
        format!("GET /ws HTTP/1.1\r\n{h}Upgrade: websocket\r\nConnection: Upgrade\r\nOrigin: https://boese.example\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: websocket\r\n\r\n"), format!("GET /ws HTTP/1.1\r\n{h}Upgrade: websocket\r\nOrigin: https://boese.example\r\n\r\n"),
        format!("POST / HTTP/1.1\r\n{h}Origin: null\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\n\r\n"), format!("POST / HTTP/1.1\r\n{h}Origin: http://127.0.0.1:{}\r\n\r\n", port ^ 1), format!("GET / HTTP/1.1\r\n{h}Sec-Fetch-Mode: no-cors\r\nsec-fetch-site:  CROSS-SITE\r\n\r\n"),
        "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".into(), "\r\n\r\n".into(), format!("GET / HTTP/1.1\nHost: 127.0.0.1:{port}\n\nOrigin: x\r\n\r\n"),
    ] { let r = talk(&mut open(port), &bad); assert!(!r.contains("200 OK"), "{bad:?} → {r:?}"); }
    assert_eq!((lock(&fake.heard).as_str(), fake.dials.load(Relaxed)), ("", 0));
    core.local.close_apps();
    std::thread::sleep(Duration::from_millis(100));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "geschlossen, sobald niemand mehr hinsieht");
    // Eine App, die drüben nicht läuft, und eine Adresse, die nur so aussieht
    let go = |url: &str, work: bool| rt().block_on(core.local.app_url(&tag("p"), url, &Rights { online: true, may: true, work, plan: work, pc: String::new(), why: None })).ok();
    assert_eq!((go("http://localhost:22/", true), go("http://localhost:3000/", false)), (None, None));
    assert_eq!(go("https://boese.example/x", true).as_deref(), Some("https://boese.example/x"));
}
/// Dieselbe Prüfung mit gewürfelten Köpfen: Sobald irgendwo ein fremder Host, eine fremde Herkunft oder eine fremde Unteranfrage steht, kommt beim PC nichts an
#[test]
fn erste_anfrage_gewuerfelt() {
    let (core, fake, ..) = core();
    let port = app(&core);
    // (Zeile, macht die Anfrage fremd)
    let lines = [
        (format!("Host: 127.0.0.1:{port}"), false), (format!("HOST:localhost:{port}"), false), ("Host: boese.example".into(), true), (format!("host:\tboese.example:{port}"), true), (format!("Host: 127.0.0.1:{port}@boese.example"), true), (format!("Host: 127.0.0.1:{}", port ^ 2), true),
        (format!("Origin: http://127.0.0.1:{port}"), false), ("Origin: https://boese.example".into(), true), (format!("oRiGiN: http://127.0.0.1:{port}.boese.example"), true), (format!("Origin: http://127.0.0.1:{}", port ^ 2), true), ("Origin: file://".into(), true), ("Origin:".into(), true),
        ("Sec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors".into(), true), ("Sec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: websocket".into(), true), ("Sec-Fetch-Site: same-origin".into(), false), ("Accept: */*".into(), false), ("X: Host: boese.example".into(), false), ("Cookie: a=\u{e4}\u{0}b".into(), false),
    ];
    let dice = |n: usize| { let mut b = [0u8; 2]; ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).unwrap(); usize::from(u16::from_be_bytes(b)) % n };
    let (mut through, mut stopped) = (0, 0);
    for i in 0..4000 {
        let mut head = format!("{} /{i}/ HTTP/1.1\r\n", ["GET", "POST", "OPTIONS", "get"][dice(4)]);
        let (mut foreign, mut hosts) = (false, 0);
        if dice(4) > 0 { head += &lines[0].0; head += "\r\n"; hosts = 1; }
        for _ in 0..dice(5) {
            let l = &lines[dice(lines.len())];
            // Sec-Fetch setzt nur der Browser, und immer genau einmal; doppelt gilt hier das erste
            if l.0.starts_with("Sec-") && head.contains("Sec-") { continue; }
            foreign |= l.1; hosts += usize::from(l.0.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("host:"))); head += &l.0; head += "\r\n";
        }
        let r = talk(&mut open(port), &(head.clone() + "\r\n"));
        let came = lock(&fake.heard).contains(&format!("/{i}/ "));
        assert_eq!(came, r.contains("200 OK"), "{head}");
        assert!(!came || (!foreign && hosts == 1), "kam durch:\n{head}");
        if came { through += 1 } else { stopped += 1 }
    }
    println!("{through} eigene kamen durch, {stopped} abgewiesen");
    assert!(through > 300 && stopped > 300);
    core.local.close();
}
/// Medien: ohne den Zufallswert kommt nichts, auch nicht als zweite Anfrage
#[test]
fn medien_brauchen_den_zufallswert() {
    let (core, fake, ..) = core();
    fake.size.store(2, Relaxed);
    let _in = rt().enter();
    let url = core.local.media_url(l::FileKind::Asset, tag("a"), None, "bild.jpg", false);
    let (port, token) = (port_of(&url), url.split('/').nth(3).unwrap().to_owned());
    assert_eq!(token.len(), 48);
    let ask = |head: String| talk(&mut open(port), &head).lines().next().unwrap_or_default().to_owned();
    assert!(ask(format!("GET /{token}/bild.jpg HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).contains("200"));
    for (path, host, method) in [("/", "127.0.0.1", "GET"), ("//", "127.0.0.1", "GET"), (&*format!("/{}", &token[..47]), "127.0.0.1", "GET"), (&*format!("/x/{token}"), "127.0.0.1", "GET"), (&*format!("/{token}/"), "localhost", "GET"), (&*format!("/{token}/"), "boese.example", "GET"), (&*format!("/{token}/"), "127.0.0.1", "POST"), (&*format!("/{}/", token.to_uppercase()), "127.0.0.1", "GET")] {
        assert!(ask(format!("{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n")).contains("404"), "{method} {path} {host}");
    }
    let two = talk(&mut open(port), &format!("GET /x HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\nGET /{token}/ HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"));
    assert_eq!((two.matches("HTTP/1.1").count(), two.contains("404")), (1, true));
    core.local.close();
}
/// Ging der Port in der Pause an jemand anderen, landen ausgegebene Adressen dort. Der Zufallswert darin gilt am neuen Port nicht mehr
#[test]
fn neuer_port_neue_zufallswerte() {
    let (core, fake, ..) = core();
    fake.size.store(2, Relaxed);
    let _in = rt().enter();
    let url = core.local.media_url(l::FileKind::Asset, tag("a"), None, "bild.jpg", false);
    let old = port_of(&url);
    core.local.pause();
    let thief = (0..200).find_map(|_| { std::thread::sleep(Duration::from_millis(10)); TcpListener::bind(("127.0.0.1", old)).ok() }).expect("der Port ist frei");
    core.local.revive();
    // Der Player in der App fragt weiter unter der alten Adresse
    let mut player = open(old);
    player.write_all(format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{old}\r\n\r\n", &url[url.find(&format!("{old}/")).unwrap() + old.to_string().len()..]).as_bytes()).unwrap();
    let mut b = [0; 1000];
    let n = thief.accept().unwrap().0.read(&mut b).unwrap();
    let stolen = String::from_utf8_lossy(&b[..n]).split('/').nth(1).unwrap().to_owned();
    // Den neuen Port findet er durch Ausprobieren; hier verrät ihn eine andere Adresse
    let new = port_of(&core.local.media_url(l::FileKind::Asset, tag("anderes"), None, "x", false));
    assert_ne!(new, old);
    let got = talk(&mut open(new), &format!("GET /{stolen}/ HTTP/1.1\r\nHost: 127.0.0.1:{new}\r\n\r\n"));
    println!("fremde App auf dem alten Port bekam den Zufallswert und damit am neuen: {:?}", got.lines().next());
    core.local.close();
    assert!(!got.contains("200 OK"), "der gestohlene Zufallswert gilt weiter");
}
/// Bleibt der Port derselbe, gelten ausgegebene Adressen weiter: Der Player läuft nach der Pause weiter
#[test]
fn gleicher_port_gleiche_adresse() {
    let (core, fake, ..) = core();
    fake.size.store(2, Relaxed);
    let _in = rt().enter();
    let url = core.local.media_url(l::FileKind::Asset, tag("a"), None, "bild.jpg", false);
    let port = port_of(&url);
    core.local.pause();
    std::thread::sleep(Duration::from_millis(200));
    core.local.revive();
    let got = talk(&mut open(port), &format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n", &url[url.find(&format!("{port}/")).unwrap() + port.to_string().len()..]));
    core.local.close();
    assert!(got.starts_with("HTTP/1.1 200"), "{got}");
}

/* ---------------------------------------------------------------- Getipptes, das nicht ankam */

/// Schließt der Mensch den Bildschirm, während die Leitung fehlt, geht der Befehl nach dem Wiederverbinden nicht doch noch hinaus. Wer wartet, bekommt seine Antwort
#[test]
fn aufgegebener_aufruf_geht_nicht_hinaus() {
    let (core, fake, ..) = core();
    let c = Client { core };
    let gap = fake.gap.clone().blocking_lock_owned();
    assert!(rt().block_on(async { timeout(Duration::from_millis(100), c.hide_session(tag("s"))).await }).is_err());
    let wait = rt().spawn({ let c = Client { core: c.core.clone() }; async move { c.park(vec![tag("s")]).await } });
    std::thread::sleep(Duration::from_millis(100));
    drop(gap);
    assert!(rt().block_on(wait).is_ok());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(*lock(&fake.called), ["park"]);
}
/// Es kann ein Passwort sein, und es könnte schon angekommen sein: Der Kern wiederholt nichts von selbst, und zweimal drücken schickt nicht zweimal
#[test]
fn verlorenes_geht_nur_auf_wunsch_und_nur_einmal_hinaus() {
    let (core, fake, watch, ears, _) = core();
    let lose = |text: &str, chars: usize, why: &str| {
        lock(&watch.unsent).clear();
        l::Events::unsent(&ears, l::Unsent { pty_id: tag("t"), text: text.into(), chars: chars as u64, why: l::Msg::with(why, "name", "Büro") });
        until("Meldung", || lock(&watch.unsent).len() == 1);
        lock(&watch.unsent)[0].clone()
    };
    let text = "\x1b[200~Räum auf\x1b[201~\rja\r";
    let u = lose(text, text.chars().count(), "remote.errLost");
    assert_eq!((u.id(), u.text().as_str(), u.chars(), u.maybe_arrived(), u.can_send_again()), (tag("t"), "Räum auf\nja\n", 10, true, true));
    assert_eq!((u.why().key.as_str(), u.why().params["name"].as_str()), ("remote.errLost", "Büro"));
    std::thread::sleep(Duration::from_millis(100));
    assert!(lock(&fake.typed).is_empty(), "nichts von selbst");
    u.send_again();
    u.send_again();
    assert!(!u.can_send_again());
    // Enter kommt mit Abstand, sonst zählte es noch zum Eingefügten
    until("noch einmal geschickt", || lock(&fake.typed).len() >= 3);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(*lock(&fake.typed), [tag("t") + " \x1b[200~Räum auf\x1b[201~", tag("t") + " \r", tag("t") + " ja\r"]);
    // Nur ein Teil ist noch da, oder es darf gar nicht hinaus: Dann bleibt es bei der Meldung
    for (text, chars, why, count) in [("abc", 2_000_000, "remote.errOffline", 2_000_000), ("abc", 3, "remote.errRight", 3), ("", 3, "remote.errRight", 3), ("\r", 1, "remote.errOffline", 0)] {
        let u = lose(text, chars, why);
        assert_eq!((u.chars(), u.maybe_arrived(), u.can_send_again()), (count, false, text == "\r"), "{text:?} {why}");
    }
    assert_eq!(lock(&fake.typed).len(), 3);
    core.local.close();
}

/// Ein Enter bestätigte ungefragt, was bei Claude gerade offen ist. Nur der PC weiß es im selben Augenblick, darum geht dort jeder Auftrag als Ganzes hin, und die App erfährt, was daraus wurde
#[test]
fn auftrag_prueft_der_pc() {
    let (core, fake, watch, ears, _) = core();
    let _in = rt().enter();
    let term = crate::Term::open(tag("t"), false, Arc::new(Dark::default()), &core);
    runs(&ears, l::TermKind::Claude);
    let typed = |want: &[&str]| { assert_eq!(*lock(&fake.typed), want.iter().map(|x| tag("t") + " " + x).collect::<Vec<_>>()); lock(&fake.typed).clear(); };
    // Roh, ohne Steuerzeichen, Klammern und Enter. Was danach getippt wird, wartet, bis der PC geantwortet hat
    let gap = fake.gap.clone().blocking_lock_owned();
    term.send_prompt("Räum\r\nauf\x1b[201~\r \n".into());
    term.write(b"x".to_vec());
    std::thread::sleep(Duration::from_millis(300));
    typed(&["Auftrag „Räum\nauf[201~“"]);
    drop(gap);
    until("danach x", || lock(&fake.typed).len() == 1);
    typed(&["x"]);
    // Auch ein bloßes Enter prüft der PC
    term.send_prompt("  ".into());
    until("leer", || lock(&fake.typed).len() == 1);
    typed(&["Auftrag „“"]);
    assert!(lock(&watch.unsent).is_empty());
    let refuse = |says: l::Result<l::Submitted>| {
        *lock(&fake.says) = Some(says);
        term.send_prompt("Räum auf\nund ab".into());
        until("Meldung", || lock(&watch.unsent).len() == 1);
        lock(&fake.typed).clear();
        lock(&watch.unsent).pop().unwrap()
    };
    let no = |key: &str| Err(l::Msg::with(key, "name", "Büro").into());
    let whole = "Räum auf\nund ab\n";
    for (says, key, text, chars, maybe, again) in [
        (no("remote.errAsks"), "remote.errAsks", whole, 14, false, true),
        (no("remote.errOffline"), "remote.errOffline", whole, 14, false, true),
        (no("remote.errLost"), "remote.errLost", whole, 14, true, true),
        (no("remote.errRight"), "remote.errRight", whole, 14, false, false),
        // Der Text steht dort schon: Es fehlt nur das Enter, und noch einmal geschickt stünde er doppelt da
        (Ok(l::Submitted::Pasted), "remote.errPasted", "\n", 0, true, false),
    ] {
        let u = refuse(says);
        assert_eq!((u.id(), u.why().key.as_str(), u.why().params["name"].as_str(), u.text().as_str(), u.chars(), u.maybe_arrived(), u.can_send_again()), (tag("t"), key, "Büro", text, chars, maybe, again));
    }
    // Noch einmal senden prüft wieder, und eine neue Absage kommt wieder an
    let u = refuse(no("remote.errAsks"));
    *lock(&fake.says) = Some(no("remote.errAsks"));
    u.send_again();
    u.send_again();
    until("wieder abgelehnt", || lock(&watch.unsent).len() == 1);
    std::thread::sleep(Duration::from_millis(100));
    typed(&["Auftrag „Räum auf\nund ab“"]);
    lock(&watch.unsent).pop().unwrap().send_again();
    until("angekommen", || !lock(&fake.typed).is_empty());
    std::thread::sleep(Duration::from_millis(100));
    assert!(lock(&watch.unsent).is_empty());
    core.local.close();
}
/// Shells kennen keine Freigabe, dort bleibt es bei Einfügen und Enter. Riss die Leitung zwischen Einfügen und Enter ab, fehlte der Text, und das Enter bestätigte allein, was am PC gerade gefragt wird
#[test]
fn enter_geht_nur_mit_seinem_text() {
    let (core, fake, watch, ears, _) = core();
    let _in = rt().enter();
    let (paste, term) = ("\x1b[200~Räum auf\x1b[201~", bash(&core, &fake));
    runs(&ears, l::TermKind::Shell);
    let typed = |want: &[&str]| assert_eq!(*lock(&fake.typed), want.iter().map(|x| tag("t") + " " + x).collect::<Vec<_>>());
    // Solange die Quittung aussteht, wartet das Enter, und was danach getippt wird, bleibt dahinter
    let gap = fake.gap.clone().blocking_lock_owned();
    term.send_prompt("Räum auf".into());
    term.write(b"x".to_vec());
    std::thread::sleep(Duration::from_millis(400));
    typed(&[paste]);
    drop(gap);
    until("Enter und x", || lock(&fake.typed).len() == 3);
    typed(&[paste, "\r", "x"]);
    // Verloren: kein Enter, und noch einmal senden schickt beides
    lock(&fake.typed).clear();
    fake.lost.store(true, Relaxed);
    term.send_prompt("Räum auf".into());
    std::thread::sleep(Duration::from_millis(400));
    typed(&[paste]);
    l::Events::unsent(&ears, l::Unsent { pty_id: tag("t"), text: format!("a{paste}"), chars: paste.chars().count() as u64 + 1, why: l::Msg::with("remote.errLost", "name", "Büro") });
    until("Meldung", || lock(&watch.unsent).len() == 1);
    let u = lock(&watch.unsent)[0].clone();
    assert_eq!((u.text().as_str(), u.chars(), u.can_send_again()), ("aRäum auf\n", 9, true));
    lock(&fake.typed).clear();
    fake.lost.store(false, Relaxed);
    u.send_again();
    until("noch einmal", || lock(&fake.typed).len() == 2);
    typed(&[&format!("a{paste}"), "\r"]);
    assert!(lock(&core.prompts).is_empty());
    core.local.close();
}
/// Eingefügtes kommt am PC Byte für Byte so an, als hätte es jemand dort eingefügt: xterm.js macht aus jedem Umbruch ein `\r` und setzt erst danach die Klammern.
/// Ein `\n` heißt in der PowerShell „Zeile darüber“: Sie stellte die Zeilen auf den Kopf, und Enter führte sie rückwärts aus
#[test]
fn eingefuegtes_kommt_an_wie_vom_pc() {
    for (text, want) in [
        ("eins", "eins"), ("eins\nzwei", "eins\rzwei"), ("eins\r\nzwei", "eins\rzwei"), ("eins\rzwei", "eins\rzwei"), ("eins\n\nzwei\r\n\r\ndrei", "eins\r\rzwei\r\rdrei"), ("eins\n", "eins\r"), ("eins\r\n", "eins\r"),
        ("\n", "\r"), ("\r\n\teins\r\r\n\n", "\r\teins\r\r\r"), ("grün 🙂\u{1b}[201~\nzwei\u{3}", "grün 🙂[201~\rzwei"),
    ] {
        for brackets in [true, false] {
            let (core, fake, ..) = core();
            let _in = rt().enter();
            *lock(&fake.terms) = json!([{ "id": tag("t"), "kind": "shell", "sessionId": "", "projectId": tag("p"), "name": "", "icon": "", "exited": false }]);
            let term = if brackets { bash(&core, &fake) } else { crate::Term::open(tag("t"), false, Arc::new(Dark::default()), &core) };
            let pasted = |s: &str| tag("t") + " " + &if brackets { format!("\x1b[200~{s}\x1b[201~") } else { s.into() };
            // Die Auskunft davor sagt dasselbe, was danach hinausgeht: Ohne Klammern führt jeder Wagenrücklauf eine Zeile aus
            let runs = if brackets { 0 } else { want.matches('\r').count() };
            assert_eq!(rt().block_on(term.runs_at_once(text.into())) as usize, runs, "{text:?}, Klammern {brackets}");
            term.paste(text.into());
            until("eingefügt", || lock(&fake.typed).len() == 1);
            assert_eq!(std::mem::take(&mut *lock(&fake.typed)), [pasted(want)], "{text:?}, Klammern {brackets}");
            // Abschicken in eine Shell ist dasselbe, danach kommt Enter. Umbrüche am Ende zählen dabei nicht
            term.send_prompt(text.into());
            let line = want.trim_end();
            let all = if line.is_empty() { vec![tag("t") + " \r"] } else { vec![pasted(line), tag("t") + " \r"] };
            until("abgeschickt", || lock(&fake.typed).len() == all.len());
            assert_eq!(*lock(&fake.typed), all, "{text:?}, Klammern {brackets}");
            core.local.close();
        }
    }
}
/// Die Liste der Terminals kam noch nicht an, etwa gleich nach dem Öffnen: Dann fragt der Kern nach. Eine Shell nähme den Auftrag nicht an, und Einfügeklammern bekommt sie nur, wenn sie danach verlangt.
/// Die PowerShell tut es nie, und der PC schickte ihr auch keine. Bleibt es offen, gilt es als Claude, und der PC prüft
#[test]
fn unbekanntes_terminal_wird_erfragt() {
    let claude = ["\x1b[200~a\rb\x1b[201~", "Auftrag „ls“"];
    for (kind, want) in [("shell", &["a\rb", "ls", "\r"][..]), ("claude", &claude), ("", &claude)] {
        let (core, fake, ..) = core();
        let _in = rt().enter();
        *lock(&fake.terms) = if kind.is_empty() { json!([]) } else { json!([{ "id": tag("t"), "kind": kind, "sessionId": "", "projectId": tag("p"), "name": "", "icon": "", "exited": false }]) };
        let term = crate::Term::open(tag("t"), false, Arc::new(Dark::default()), &core);
        term.paste("a\nb".into());
        term.send_prompt("ls".into());
        until("angekommen", || lock(&fake.typed).len() == want.len());
        assert_eq!(*lock(&fake.typed), want.iter().map(|x| tag("t") + " " + x).collect::<Vec<_>>(), "{kind}");
        assert_eq!(*lock(&fake.called), if kind.is_empty() { vec!["terms"; 2] } else { vec!["terms"] });
        core.local.close();
    }
}
/// Eine geparkte Sitzung hat eben ein anderes Gerät geweckt, und dort ist schon eine Frage offen: Der PC fügt die Nachricht nur ein und sagt es dazu. Ohne Meldung hielte sie der Mensch für abgeschickt
#[test]
fn nachricht_beim_wecken_bleibt_in_der_eingabe() {
    for pasted in [true, false] {
        let (core, fake, watch, ..) = core();
        *lock(&fake.opened) = if pasted { json!({ "ok": true, "ptyId": tag("t"), "pasted": true }) } else { json!({ "ok": true, "ptyId": tag("t") }) };
        let client = Client { core: core.clone() };
        assert_eq!(rt().block_on(client.open_session(tag("s"), Some("Räum auf".into()), 80, 24)).ok(), Some(tag("t")));
        until("Meldung", || lock(&watch.unsent).len() == usize::from(pasted));
        if let Some(u) = lock(&watch.unsent).first() {
            // Der Text steht am PC, es fehlt nur das Enter. Noch einmal gesendet stünde er doppelt da
            assert_eq!((u.id(), u.why().key.as_str(), u.text().as_str(), u.chars(), u.maybe_arrived(), u.can_send_again()), (tag("t"), "remote.errPasted", "\n", 0, true, false));
        }
        core.local.close();
    }
}
/// Gleich nach dem Öffnen kennt der Kern die Liste der Terminals noch nicht, und der PC lässt sich Zeit. Wer einfügen will, wartet nicht länger als eine Sekunde, und der Aufruf hält
/// den Thread der Oberfläche nie auf. Weiß es niemand, wird gefragt: Sonst liefe ungefragt los, was die App für harmlos hielt
#[test]
fn auskunft_vor_dem_einfuegen_wartet_nicht_lange() {
    for (kind, in_time, late) in [("shell", 2, 2), ("claude", 0, 2), ("", 2, 2)] {
        let (core, fake, ..) = core();
        let _in = rt().enter();
        *lock(&fake.terms) = if kind.is_empty() { json!([]) } else { json!([{ "id": tag("t"), "kind": kind, "sessionId": "", "projectId": tag("p"), "name": "", "icon": "", "exited": false }]) };
        let term = crate::Term::open(tag("t"), false, Arc::new(Dark::default()), &core);
        let gap = fake.gap.clone().blocking_lock_owned();
        // Ohne Umbruch steht es fest, ohne den PC
        for text in ["", "eins", "\u{3}\u{1b}"] { assert_eq!(rt().block_on(term.runs_at_once(text.into())), 0, "{text:?}"); }
        let begun = std::time::Instant::now();
        let mut asked = Box::pin(term.runs_at_once("eins\nzwei\ndrei".into()));
        assert!(asked.as_mut().poll(&mut Context::from_waker(std::task::Waker::noop())).is_pending());
        let step = begun.elapsed();
        assert!(step < Duration::from_millis(100), "{kind}: Der Aufruf hielt {step:?} auf");
        assert_eq!(rt().block_on(asked), late, "{kind}, der PC schweigt");
        let took = begun.elapsed();
        assert!((Duration::from_millis(900)..Duration::from_millis(2500)).contains(&took), "{kind}: {took:?}");
        drop(gap);
        assert_eq!(rt().block_on(term.runs_at_once("eins\r\nzwei\r\ndrei".into())), in_time, "{kind}, der PC antwortet");
        // Verlangt das Programm Klammern, hält es alles, was auch immer in der Liste steht. Nimmt es das zurück, etwa für einen laufenden Befehl, nicht mehr
        for (says, runs) in [("\x1b[?2004h", 0), ("\x1b[?2004l", 2)] {
            lock(&fake.ear).clone().unwrap().data(says);
            until(says, || rt().block_on(term.runs_at_once("eins\nzwei\n".into())) == runs);
        }
        term.detach();
        assert_eq!(rt().block_on(term.runs_at_once("eins\n".into())), 0, "abgehängt geht auch nichts hinaus");
        assert!(lock(&fake.typed).is_empty(), "nur gefragt");
        core.local.close();
    }
    // Eine Sitzung, die im Stand steht, ist bekannt: Bei Claude fragt niemand nach, auch nicht den PC
    let (core, fake, ..) = core();
    let _in = rt().enter();
    let gap = fake.gap.clone().blocking_lock_owned();
    let one = json!([{ "id": tag("s"), "projectId": tag("p"), "cwd": "", "title": "S", "icon": "", "lastPrompt": "", "lastActivity": 1, "createdAt": 1, "ptyId": tag("t"), "keep": false }]);
    *lock(&fake.state) = Arc::new(State { sessions: serde_json::from_value(one).unwrap(), ..State::default() });
    let term = crate::Term::open(tag("t"), false, Arc::new(Dark::default()), &core);
    assert_eq!(rt().block_on(term.runs_at_once("eins\nzwei\n".into())), 0);
    drop(gap);
    core.local.close();
}
/// Im Schlaf stehen die Zeitgeber: Was beim Einschlafen noch anstand, ginge sonst Stunden später hinaus und träfe auf etwas anderes
#[test]
fn getipptes_verfaellt_im_schlaf() {
    let (core, fake, watch, ears, _) = core();
    let _in = rt().enter();
    let term = bash(&core, &fake);
    let mut n = 0;
    let mut told = || { n += 1; until("Meldung", || lock(&watch.unsent).len() == n); lock(&watch.unsent)[n - 1].clone() };
    term.after(3_600_000, Op::Write("ja".into()));
    let u = told();
    assert_eq!((u.id(), u.text().as_str(), u.maybe_arrived(), u.can_send_again(), u.why().params["name"].as_str()), (tag("t"), "ja", false, true, "Büro"));
    let paste = "\x1b[200~Räum auf\x1b[201~";
    term.after(3_600_000, Op::Prompt("Räum auf".into()));
    let u = told();
    assert_eq!((u.text().as_str(), u.why().key.as_str(), u.why().params["name"].as_str(), u.maybe_arrived(), u.can_send_again()), ("Räum auf\n", "remote.errOffline", "Büro", false, true));
    runs(&ears, l::TermKind::Shell);
    for (op, text) in [(Op::Paste("Räum\nauf".into()), "Räum\nauf"), (Op::Prompt("Räum auf".into()), "Räum auf\n"), (Op::Prompt(String::new()), "\n")] {
        term.after(3_600_000, op);
        assert_eq!(told().text(), text);
    }
    assert!(lock(&fake.typed).is_empty());
    // Der Text ging noch hinaus, erst danach schlief es ein
    term.after(14_950, Op::Prompt("Räum auf".into()));
    assert_eq!(told().text(), "\n");
    assert_eq!(*lock(&fake.typed), [tag("t") + " " + paste]);
    // Danach geht es weiter wie immer
    term.write(b"x".to_vec());
    until("weiter", || lock(&fake.typed).len() == 2);
    core.local.close();
}
/// Ab jetzt weiß der Kern, was in „t“ läuft
fn runs(ears: &Ears, kind: l::TermKind) { l::Events::term(ears, l::TermInfo { id: tag("t"), kind, session_id: String::new(), project_id: tag("p"), name: String::new(), icon: String::new(), exited: false }); }
/// Ein Terminal, dessen Eingabezeile Einfügeklammern verlangt
fn bash(core: &Arc<Core>, fake: &Fake) -> Arc<crate::Term> {
    let page = Arc::new(Dark::default());
    let term = crate::Term::open(tag("t"), false, page.clone(), core);
    lock(&fake.ear).clone().unwrap().data("\x1b[?2004h$ ");
    until("Eingabezeile", || page.0.load(Relaxed));
    term
}
/// Merkt sich nur, dass etwas kam
#[derive(Default)]
struct Dark(AtomicBool);
impl TermSink for Dark { fn reset(&self) {} fn resumed(&self) {} fn caught_up(&self) {} fn data(&self, _: Vec<u8>) { self.0.store(true, Relaxed); } fn size(&self, _: u16, _: u16, _: bool, _: String) {} fn ended(&self, _: i32) {} fn away(&self) {} }

/* ---------------------------------------------------------------- Eine Gegenstelle in fremder Hand */

/// 500 Meldungen „Terminal neu“ je Sekunde lässt die Leitung zu, jede bis zu 11.000 Zeichen. Gemerkt werden je PC höchstens so viele, wie der Kern auch abfragt
#[test]
fn terminals_haben_eine_grenze() {
    let (core, _, _, ears, _) = core();
    for i in 0..50_000 { l::Events::term(&ears, l::TermInfo { id: tag(&format!("t{i}")), kind: l::TermKind::Shell, session_id: String::new(), project_id: tag("p"), name: "x".repeat(1000), icon: String::new(), exited: i % 2 == 0 }); }
    let n = lock(&core.terms).len();
    println!("{n} Terminals gemerkt nach 50.000 Meldungen, das sind 100 s auf einer Leitung");
    assert!(n <= 1000, "{n} Terminals; beim Abfragen nimmt der Kern höchstens 1000");
    // Ein anderer PC kommt trotzdem zu seinen, und wer hier eines beendet, macht Platz
    let term = |id: String, exited| l::Events::term(&ears, l::TermInfo { id, kind: l::TermKind::Shell, session_id: String::new(), project_id: tag("p"), name: String::new(), icon: String::new(), exited });
    let other = l::with_peer("zyxwvutsrq", "t");
    term(other.clone(), false);
    term(tag("zu viel"), false);
    assert!(lock(&core.terms).contains_key(&other) && !lock(&core.terms).contains_key(&tag("zu viel")));
    term(tag("t1"), true);
    term(tag("zu viel"), false);
    assert!(lock(&core.terms).contains_key(&tag("zu viel")) && !lock(&core.terms).contains_key(&tag("t1")));
}
/// Ein Asset von angeblich 1000 Byte: Kopien enden wie am Desktop bei 200 MB, Vorschaubilder viel früher. Die holt die App von selbst, sobald sie zu sehen sind
#[test]
fn kopien_haben_eine_grenze() {
    let (core, fake, _, _, dir) = core();
    for (kind, size, fits) in [(l::FileKind::Thumb, 9_000_000, false), (l::FileKind::Asset, 201_000_000, false), (l::FileKind::Thumb, 300_000, true), (l::FileKind::Asset, 9_000_000, true)] {
        fake.size.store(size, Relaxed);
        let (before, r) = (core.cache.size(), rt().block_on(core.copy(kind, tag("a"), None)));
        assert_eq!((r.is_ok(), core.cache.size() - before), (fits, if fits { u64::from(size) } else { 0 }), "{kind:?} mit {size} Byte");
    }
    let _ = std::fs::remove_dir_all(dir);
}
/// Hebt die andere Seite auf, gehen auch die Kopien ihrer Dateien. Sie liegen unverschlüsselt da und warteten sonst, bis der Mensch den Eintrag wegklickt
#[test]
fn kopien_gehen_mit_dem_aufheben() {
    let (core, fake, _, _, dir) = core();
    fake.size.store(1000, Relaxed);
    let copy = rt().block_on(core.copy(l::FileKind::Asset, tag("a"), None)).unwrap_or_else(|_| panic!("Kopie"));
    assert!(copy.starts_with(&dir) && copy.exists());
    *lock(&fake.status) = Some(l::PeerStatus::Removed);
    *lock(&fake.state) = Arc::default();
    let _in = rt().enter();
    core.changed();
    std::thread::sleep(Duration::from_millis(500));
    let there = copy.exists();
    let _ = std::fs::remove_dir_all(dir);
    println!("aufgehoben, Kopie noch da: {there}");
    assert!(!there);
}
/// Dasselbe, wenn es geschah, während die App zu war, und für eine Datei, die gerade noch unterwegs ist
#[test]
fn kopien_gehen_auch_beim_start_und_mittendrin() {
    let (core, fake, _, ears, dir) = core();
    fake.size.store(1000, Relaxed);
    let copy = rt().block_on(core.copy(l::FileKind::Asset, tag("a"), None)).unwrap_or_else(|_| panic!("Kopie"));
    *lock(&fake.status) = Some(l::PeerStatus::Removed);
    // Der Stand ist noch der alte: Das Holen begann vor dem Aufheben
    assert!(rt().block_on(core.copy(l::FileKind::Thumb, tag("a"), None)).is_err() && core.cache.size() == 0);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, "von gestern").unwrap();
    drop((core, ears));
    let _next = Core::new(fake, &Ears::default(), Arc::new(Watch::default()), dir.clone());
    std::thread::sleep(Duration::from_millis(500));
    let there = copy.exists();
    let _ = std::fs::remove_dir_all(dir);
    assert!(!there);
}
/// Namen aus dem Netz führen nie aus dem Ordner der Kopien hinaus
#[test]
fn namen_bleiben_im_ordner() {
    let dir = std::env::temp_dir().join(format!("wb-angriff-{}", crate::random_hex(6)));
    let c = Cache::new(dir.clone());
    for name in ["../../x", "..", ".", "", "/etc/passwd", "C:\\Windows\\x", "a\0b", "~", "~/x", "%2e%2e%2fx", "a\u{202e}gpj.exe", "\u{2024}\u{2024}/x", ".teil-", &"ä".repeat(5000), "a\r\nb", "...", " . "] {
        let p = rt().block_on(c.get(KEY, &cache::sign(&[name]), name, async { Ok(Body { status: 200, mime: String::new(), length: 1, range: None, from: Origin::Here(vec![1]) }) })).unwrap_or_else(|_| panic!("{name:?}"));
        assert!(p.canonicalize().unwrap().starts_with(dir.canonicalize().unwrap().join(KEY)) && p.components().count() == dir.components().count() + 3, "{name:?} → {p:?}");
    }
    c.clear();
}

/* ---------------------------------------------------------------- Rückrufe */

/// Wirft die App in `changed`, macht UniFFI daraus eine Panik im Thread der Glocke. Sie kostet nur diese eine Meldung
#[test]
fn ein_fehler_der_app_kostet_nur_eine_meldung() {
    let (core, _, watch, ..) = core();
    watch.broken.store(1, Relaxed);
    core.bell.changed(Part::Sessions);
    std::thread::sleep(Duration::from_millis(400));
    for _ in 0..3 { core.bell.changed(Part::Sessions); std::thread::sleep(Duration::from_millis(400)); }
    let n = watch.changes.load(Relaxed);
    println!("nach einem Fehler in der App kamen noch {n} von 3 Meldungen an");
    assert_eq!(n, 3);
}
/// Dasselbe in der Senke eines Terminals: Die Ausgabe danach kommt an, und die Leitung bekommt nichts davon mit
#[test]
fn ein_fehler_der_app_haelt_kein_terminal_an() {
    #[derive(Default)]
    struct Sink(Mutex<Vec<String>>, AtomicUsize);
    impl TermSink for Sink {
        fn reset(&self) { panic!("Fehler in der App"); }
        fn resumed(&self) {}
        fn caught_up(&self) { panic!("Fehler in der App"); }
        fn data(&self, b: Vec<u8>) { lock(&self.0).push(String::from_utf8(b).unwrap()); assert!(self.1.fetch_add(1, Relaxed) > 0, "Fehler in der App"); }
        fn size(&self, _: u16, _: u16, _: bool, _: String) { panic!("Fehler in der App"); }
        fn ended(&self, _: i32) {}
        fn away(&self) {}
    }
    let (demo, sink) = (Client::demo("de".into(), String::new(), std::env::temp_dir().join(format!("wb-angriff-{}", crate::random_hex(6))).to_string_lossy().into_owned(), Arc::new(Watch::default())), Arc::new(Sink::default()));
    let pty = demo.sessions().into_iter().find_map(|s| s.pty_id).unwrap();
    let term = demo.attach(pty, sink.clone(), false);
    std::thread::sleep(Duration::from_millis(500));
    term.resize(60, 20);
    term.write(b"hallo".to_vec());
    std::thread::sleep(Duration::from_millis(1500));
    let got = lock(&sink.0).len();
    assert!(got > 1, "{got} Ausgaben");
}
/// Die Ziffern des Vergleichs stehen in keiner Ausgabe zur Fehlersuche
#[test]
fn ziffern_nie_in_debug() {
    let p = Pairing { step: PairStep::Compare, peer_name: "Büro".into(), code: "193746".into() };
    assert_eq!(format!("{p:?}"), "Pairing { step: Compare, peer_name: \"Büro\", code: 6 Zeichen }");
}
/// Die Senke der App geht mit dem Abhängen, auch wenn sie es selbst tut, während sie gerade gerufen wird
#[test]
fn abhaengen_laesst_die_senke_los() {
    #[derive(Default)]
    struct Sink(OnceLock<Mutex<Option<Arc<Term>>>>, AtomicUsize);
    impl TermSink for Sink {
        fn reset(&self) {}
        fn resumed(&self) {}
        fn caught_up(&self) {}
        fn data(&self, _: Vec<u8>) { self.1.fetch_add(1, Relaxed); if let Some(t) = self.0.get().and_then(|t| lock(t).take()) { t.detach(); } }
        fn size(&self, _: u16, _: u16, _: bool, _: String) {}
        fn ended(&self, _: i32) {}
        fn away(&self) {}
    }
    let demo = Client::demo("de".into(), String::new(), std::env::temp_dir().join(format!("wb-angriff-{}", crate::random_hex(6))).to_string_lossy().into_owned(), Arc::new(Watch::default()));
    let pty = demo.sessions().into_iter().find_map(|s| s.pty_id).unwrap();
    let sink = Arc::new(Sink::default());
    let term = demo.attach(pty.clone(), sink.clone(), false);
    assert_eq!(Arc::strong_count(&sink), 2);
    term.detach();
    assert_eq!(Arc::strong_count(&sink), 1);
    let sink = Arc::new(Sink::default());
    let term = demo.attach(pty, sink.clone(), false);
    let _ = sink.0.set(Mutex::new(Some(term.clone())));
    term.write(b"hallo\r".to_vec());
    std::thread::sleep(Duration::from_millis(1500));
    assert!(Arc::strong_count(&sink) == 1 && sink.1.load(Relaxed) > 0, "{} {}", Arc::strong_count(&sink), sink.1.load(Relaxed));
}

/* ---------------------------------------------------------------- Antworten auf eine Frage */

#[derive(Default)]
struct Page(Mutex<String>);
impl TermSink for Page {
    fn reset(&self) { lock(&self.0).clear(); }
    fn resumed(&self) {}
    fn caught_up(&self) {}
    fn data(&self, b: Vec<u8>) { lock(&self.0).push_str(&String::from_utf8_lossy(&b)); }
    fn size(&self, _: u16, _: u16, _: bool, _: String) {}
    fn ended(&self, _: i32) {}
    fn away(&self) {}
}
/// Ein Terminal, an dem gerade die erste Frage steht
struct Ask { core: Arc<Core>, fake: Arc<Fake>, watch: Arc<Watch>, term: Arc<crate::Term>, page: Arc<Page>, ear: Arc<dyn l::TermSink>, _ears: Ears }
impl Ask {
    fn new() -> Self {
        let (core, fake, watch, ears, _) = core();
        let page = Arc::new(Page::default());
        runs(&ears, l::TermKind::Claude);
        let term = crate::Term::open(tag("t"), false, page.clone(), &core);
        let ear = lock(&fake.ear).clone().unwrap();
        let a = Ask { core, fake, watch, term, page, ear, _ears: ears };
        a.line(|e| { e.reset(); e.data("Frage 1"); e.caught_up(); });
        a
    }
    /// Wie in der Leitung: Die Senke wird aus der Laufzeit heraus gerufen
    fn line(&self, f: impl FnOnce(&dyn l::TermSink) + Send + 'static) { let ear = self.ear.clone(); rt().block_on(async { tokio::spawn(async move { f(&*ear) }).await.unwrap() }); }
    fn answer(&self, keys: &str) -> std::sync::mpsc::Receiver<(bool, Duration, String)> {
        let (tell, told) = std::sync::mpsc::channel();
        let (term, page, keys, at) = (self.term.clone(), self.page.clone(), keys.as_bytes().to_vec(), Instant::now());
        rt().spawn(async move { let r = term.answer(keys).await; let _ = tell.send((r, at.elapsed(), lock(&page.0).clone())); });
        told
    }
    /// Wie es in der Liste um die Sitzung in diesem Terminal steht, seit `at`
    fn stands(&self, status: &str, at: i64) {
        let mut s = State::clone(&lock(&self.fake.state));
        let one = json!([{ "id": tag("s"), "projectId": tag("p"), "cwd": "C:\\p", "title": "S", "icon": "", "lastPrompt": "", "lastActivity": 1, "createdAt": 1, "ptyId": tag("t"), "keep": false,
            "live": { "pid": 1, "status": status, "waitingFor": "permission", "where": "hier", "startedAt": 1, "statusAt": at } }]);
        s.sessions = serde_json::from_value(one).unwrap();
        *lock(&self.fake.state) = Arc::new(s);
    }
    fn typed(&self) -> Vec<String> { lock(&self.fake.typed).iter().map(|t| t.replace(&tag("t"), "").trim_start().to_string()).collect() }
    /// Grund, vielleicht angekommen, noch einmal sendbar
    fn lost(&self) -> Vec<(String, bool, bool)> { std::thread::sleep(Duration::from_millis(100)); lock(&self.watch.unsent).iter().map(|u| (u.why().key, u.maybe_arrived(), u.can_send_again())).collect() }
}
const SOON: Duration = Duration::from_secs(10);
fn hush(ms: u64) { std::thread::sleep(Duration::from_millis(ms)); }

/// Zwei Freigaben hintereinander über eine langsame Leitung: Wer auf die erste antwortet, erfährt erst mit der zweiten vor Augen, dass es weitergeht. Bis dahin geht keine zweite Antwort hinaus
#[test]
fn antwort_wartet_auf_das_neue_bild() {
    let a = Ask::new();
    let (gap, road) = (a.fake.gap.clone().blocking_lock_owned(), a.fake.road.clone().blocking_lock_owned());
    a.term.write(b"\x1b[B".to_vec());
    let first = a.answer("\r");
    until("hinaus", || a.typed().len() == 2);
    // Was danach getippt wird, wartet nicht auf die Quittung
    a.term.write(b"x".to_vec());
    until("und das Nächste", || a.typed().len() == 3);
    assert_eq!(a.typed(), ["\x1b[B", "Antwort „\\r“", "x"]);
    assert!(!a.answer("1").recv_timeout(SOON).unwrap().0, "die zweite daneben");
    // Ausgabe vor der Quittung gehört noch zur ersten Frage
    a.line(|e| e.data(" blinkt"));
    hush(500);
    drop(gap);
    hush(500);
    assert!(first.try_recv().is_err(), "quittiert, aber noch das alte Bild");
    a.line(|e| e.data(" Frage"));
    hush(500);
    // Der Rest hängt im Netz und kommt vor der Antwort auf die Rückfrage
    assert!(first.try_recv().is_err(), "erst nach einem Hin- und Rückweg");
    a.line(|e| { e.data(" zwei"); e.data(" komplett"); });
    drop(road);
    let (ok, _, seen) = first.recv_timeout(SOON).unwrap();
    assert_eq!((ok, seen.as_str()), (true, "Frage 1 blinkt Frage zwei komplett"));
    // Jetzt darf die nächste
    let second = a.answer("2");
    a.line(|e| e.data(" fertig"));
    assert!(second.recv_timeout(SOON).unwrap().0);
    assert_eq!((a.typed().len(), a.lost().len()), (4, 0));
    a.core.local.close();
}
/// Steht nicht das aktuelle Bild an der Senke, meint die Antwort vielleicht eine andere Frage
#[test]
fn antwort_nur_zum_aktuellen_bild() {
    let a = Ask::new();
    let no = |what: &str, why: &str, n: usize| {
        assert!(!a.answer("1").recv_timeout(SOON).unwrap().0, "{what}");
        assert_eq!((a.lost().len(), a.lost().last().unwrap().clone(), a.typed().len()), (n, (why.into(), false, false), 0), "{what}");
    };
    a.line(|e| e.resumed());
    no("nach einem Abriss, noch nicht nachgekommen", "remote.errOffline", 1);
    a.line(|e| e.away());
    no("gerade nicht zu haben", "remote.errRefused", 2);
    a.line(|e| e.reset());
    no("kommt eben wieder", "remote.errOffline", 3);
    a.line(|e| e.ended(0));
    no("zu Ende", "remote.errRefused", 4);
    // Kommt der neue Anfang erst, während die Antwort hier noch in der Reihe steht, gilt sie ebenso wenig
    a.line(|e| { e.reset(); e.caught_up(); });
    let gap = a.fake.gap.clone().blocking_lock_owned();
    a.term.send_prompt("Räum auf".into());
    until("Auftrag wartet", || a.typed().len() == 1);
    let late = a.answer("1");
    hush(100);
    a.line(|e| { e.resumed(); e.data("andere Frage"); e.caught_up(); });
    drop(gap);
    assert!(!late.recv_timeout(SOON).unwrap().0);
    assert_eq!((a.lost().len(), a.typed().len()), (5, 1));
    // Angehängt, aber leer: nichts zu senden und nichts zu melden
    assert!(!a.answer("").recv_timeout(SOON).unwrap().0);
    assert_eq!(a.lost().len(), 5);
}
/// Riss die Leitung vor der Quittung, weiß niemand, ob sie ankam. Danach ist sie ausgeführt, und eine Meldung wäre falsch
#[test]
fn antwort_und_abriss() {
    let a = Ask::new();
    for (key, maybe) in [("remote.errLost", true), ("remote.errOffline", false), ("remote.errRight", false)] {
        *lock(&a.fake.acked) = Some(l::Msg::new(key).into());
        assert!(!a.answer("1").recv_timeout(SOON).unwrap().0);
        assert_eq!(a.lost().last().unwrap(), &(key.to_string(), maybe, false));
    }
    let n = a.lost().len();
    // quittiert, dann reißt es und geht weiter
    let first = a.answer("1");
    hush(200);
    a.line(|e| { e.resumed(); e.data("Frage 2"); e.caught_up(); });
    assert!(!first.recv_timeout(SOON).unwrap().0);
    // quittiert, und die Rückfrage kommt nicht mehr durch
    a.fake.cut.store(true, Relaxed);
    let next = a.answer("1");
    a.line(|e| e.data("Frage 3"));
    assert!(!next.recv_timeout(SOON).unwrap().0);
    assert_eq!((n, a.lost().len(), a.typed().len()), (3, 3, 5));
}
/// Verändert die Taste nichts, sind die Tasten nach 3 s wieder frei; hört die Ausgabe nicht auf, nach gut 5
#[test]
fn antwort_ohne_neues_bild() {
    let a = Ask::new();
    let (ok, took, _) = a.answer("9").recv_timeout(SOON).unwrap();
    assert!(ok && (2900..4500).contains(&took.as_millis()), "nichts Neues: {took:?}");
    let told = a.answer("1");
    let (ok, took, _) = loop {
        a.line(|e| e.data("."));
        if let Ok(r) = told.recv_timeout(Duration::from_millis(50)) { break r; }
    };
    assert!(ok && (4900..8000).contains(&took.as_millis()), "Dauerausgabe: {took:?}");
    assert_eq!(a.lost().len(), 0);
}
/// Nach der ersten Antwort zeichnet Claude sofort „arbeitet“, die zweite Frage kommt vielleicht erst Sekunden später. Dazwischen geht keine Antwort hinaus, auch wenn die App ihre Tasten noch zeigt
#[test]
fn zwischen_zwei_fragen() {
    let a = Ask::new();
    a.stands("waiting", 1);
    let first = a.answer("1");
    a.line(|e| e.data(" arbeitet"));
    hush(900);
    assert!(first.try_recv().is_err(), "in der Liste steht noch die beantwortete Frage");
    a.stands("busy", 2);
    // Die Zeile „arbeitet“ zählt weiter; darauf wartet niemand
    a.line(|e| e.data(" 1 s"));
    let (ok, _, seen) = first.recv_timeout(Duration::from_millis(200)).unwrap();
    assert_eq!((ok, seen.as_str()), (true, "Frage 1 arbeitet 1 s"));
    for _ in 0..3 { assert!(!a.answer("1").recv_timeout(Duration::from_millis(200)).unwrap().0, "Claude arbeitet"); }
    // Tippen darf man immer
    a.term.write(b"1".to_vec());
    until("getippt", || a.typed().len() == 2);
    a.line(|e| e.data(" Frage 2"));
    assert!(!a.answer("1").recv_timeout(SOON).unwrap().0, "das Bild ist da, in der Liste steht noch „arbeitet“");
    a.stands("waiting", 3);
    let second = a.answer("2");
    a.line(|e| e.data(" fertig"));
    a.stands("idle", 4);
    assert!(second.recv_timeout(Duration::from_millis(500)).unwrap().0);
    assert_eq!((a.typed(), a.lost().len()), (["Antwort „1“", "1", "Antwort „2“"].map(String::from).to_vec(), 0));
}
/// Ohne Pause dazwischen: Steht die nächste Frage in der Liste, zählt nur noch ihr Bild. Ändert sich dort nichts, sind die Tasten nach 1,5 s wieder frei
#[test]
fn naechste_frage_sofort() {
    let a = Ask::new();
    a.stands("waiting", 1);
    for (told, least) in [(true, 300), (false, 1500)] {
        let next = a.answer("1");
        hush(50);
        a.line(|e| e.data(" nächste"));
        if told { a.stands("waiting", 2); }
        let (ok, took, _) = next.recv_timeout(SOON).unwrap();
        assert!(ok && (least..least + 900).contains(&took.as_millis()), "{took:?}");
    }
    // Wartet die Antwort noch in der Reihe, und inzwischen steht dort eine andere Frage, war sie nicht gemeint
    let (n, gap) = (a.typed().len(), a.fake.gap.clone().blocking_lock_owned());
    a.term.send_prompt("Räum auf".into());
    until("Auftrag wartet", || a.typed().len() == n + 1);
    let late = a.answer("1");
    hush(50);
    a.stands("waiting", 3);
    drop(gap);
    assert!(!late.recv_timeout(SOON).unwrap().0);
    assert_eq!((a.typed().len(), a.lost().len()), (n + 1, 0));
}
/// „1“ und gleich zurück zur Tafel ist der häufigste Ablauf: Die Antwort geht hinaus, und gemeldet wird nur, was wirklich verloren ging
#[test]
fn abhaengen_haelt_die_antwort_nicht_auf() {
    for lost in [false, true] {
        let a = Ask::new();
        if lost { *lock(&a.fake.acked) = Some(l::Msg::new("remote.errLost").into()); }
        let gap = a.fake.gap.clone().blocking_lock_owned();
        // Noch in der Reihe, nicht einmal hinaus
        a.term.send_prompt("Räum auf".into());
        until("Auftrag wartet", || a.typed().len() == 1);
        let told = a.answer("1");
        hush(50);
        a.term.detach();
        drop(gap);
        assert!(!told.recv_timeout(SOON).unwrap().0);
        assert_eq!(a.typed().last().unwrap(), "Antwort „1“");
        assert_eq!(a.lost().len(), usize::from(lost));
        assert!(!a.answer("1").recv_timeout(SOON).unwrap().0, "abgehängt");
        assert_eq!(a.typed().len(), 2);
    }
}
