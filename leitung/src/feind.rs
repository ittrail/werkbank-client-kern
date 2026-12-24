//! Der Proxy als Gegner und falsche Gegenstellen am anderen Ende der Leitung: Was hier durchkäme, wäre eine Sicherheitslücke.
use std::{path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering::Relaxed}}, time::Duration};

use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use tokio::{io::{AsyncReadExt, AsyncWriteExt, DuplexStream}, net::{TcpListener, TcpStream}};
use tokio_tungstenite::{WebSocketStream, accept_async_with_config, tungstenite::{Message, protocol::{CloseFrame, WebSocketConfig}}};

use crate::{ident::*, sim::Dice, tls::{TunnelError, provider, secure}, *};

/* ---------------------------------------------------------------- Tunnel */

/// Jemand mit Schlüssel und passendem Zertifikat, so wie Werkbank es ausstellt
struct Someone { id: DeviceId, cert: Vec<u8>, key: Vec<u8> }
fn someone() -> Someone {
    let rng = ring::rand::SystemRandom::new();
    let key = ring::signature::EcdsaKeyPair::generate_pkcs8(&ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap().as_ref().to_vec();
    let me = Identity::load(Arc::new(SoftKey::from_pkcs8(&key, Duration::ZERO)), None).unwrap();
    Someone { id: me.id, cert: me.cert().to_vec(), key }
}
fn me() -> Identity { Identity::load(Arc::new(SoftKey::new(Duration::from_millis(5))), None).unwrap() }
/// Nimmt an wie eine Werkbank und schickt danach say. alpn '' = keines
async fn accept(io: DuplexStream, who: &Someone, cert: &[u8], tls13: bool, alpn: &str, say: &[u8]) {
    let versions: &[&rustls::SupportedProtocolVersion] = if tls13 { &[&rustls::version::TLS13] } else { &[&rustls::version::TLS12] };
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(who.key.clone()));
    // Ein Zertifikat, das nicht zum Schlüssel passt, lehnt rustls sonst schon hier ab
    let signer = rustls::crypto::ring::sign::any_ecdsa_type(&key).unwrap();
    #[derive(Debug)]
    struct One(Arc<rustls::sign::CertifiedKey>);
    impl rustls::server::ResolvesServerCert for One { fn resolve(&self, _h: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> { Some(self.0.clone()) } }
    let mut c = rustls::ServerConfig::builder_with_provider(provider()).with_protocol_versions(versions).unwrap().with_no_client_auth()
        .with_cert_resolver(Arc::new(One(Arc::new(rustls::sign::CertifiedKey::new(vec![CertificateDer::from(cert.to_vec())], signer)))));
    if !alpn.is_empty() { c.alpn_protocols = vec![alpn.as_bytes().to_vec()]; }
    if let Ok(mut s) = tokio_rustls::TlsAcceptor::from(Arc::new(c)).accept(io).await {
        let _ = s.write_all(say).await;
        let _ = s.flush().await;
        let _ = s.read(&mut [0; 16]).await;
    }
}
#[tokio::test(flavor = "multi_thread")]
async fn nur_die_richtige_gegenstelle() {
    let (far, other) = (someone(), someone());
    let run = async |who: &Someone, cert: &[u8], tls13: bool, alpn: &str, say: &[u8]| {
        let ((near, end), me) = (tokio::io::duplex(64 * 1024), me());
        // Sofort wieder auflegen, sonst wartet die Gegenseite auf uns
        tokio::join!(async { secure(near, &me, far.id).await.map(drop) }, accept(end, who, cert, tls13, alpn, say)).0
    };
    assert_eq!(run(&far, &far.cert, true, "h2", &[1]).await, Ok(()));
    assert_eq!(run(&far, &far.cert, true, "h2", &[0]).await, Err(TunnelError::Refused), "bewiesen, aber sie will uns nicht");
    assert_eq!(run(&far, &far.cert, true, "h2", &[7]).await, Err(TunnelError::Refused));
    assert_eq!(run(&other, &other.cert, true, "h2", &[1]).await, Err(TunnelError::WrongPeer), "der Proxy setzt jemand anderen ans Ende");
    assert_eq!(run(&other, &far.cert, true, "h2", &[1]).await, Err(TunnelError::Tls), "fremdes Zertifikat gezeigt, aber der Schlüssel dazu fehlt");
    assert_eq!(run(&far, &far.cert, false, "h2", &[1]).await, Err(TunnelError::Tls), "älteres TLS");
    assert_eq!(run(&far, &far.cert, true, "", &[1]).await, Err(TunnelError::NoIdentity), "ohne h2");
    let mut long = far.cert.clone();
    long.resize(5000, 0);
    for bad in [&long[..], &far.cert[..50], b"kein Zertifikat"] { assert_eq!(run(&far, bad, true, "h2", &[1]).await, Err(TunnelError::NoIdentity)); }
}
#[tokio::test(flavor = "multi_thread")]
async fn kaputter_handschlag() {
    let far = someone();
    // Müll, sofortiges Ende, Schweigen
    let (near, mut end) = tokio::io::duplex(4096);
    end.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await.unwrap();
    assert_eq!(secure(near, &me(), far.id).await.err(), Some(TunnelError::Tls));
    let (near, end) = tokio::io::duplex(4096);
    drop(end);
    assert_eq!(secure(near, &me(), far.id).await.err(), Some(TunnelError::Gone));
    let (near, _end) = tokio::io::duplex(4096);
    assert_eq!(secure(near, &me(), far.id).await.err(), Some(TunnelError::Time));
}
/// Der Sicherheitsspeicher verweigert, etwa weil das Gerät gesperrt ist: kein Absturz und kein „die andere Seite ist schuld“
#[tokio::test(flavor = "multi_thread")]
async fn schluessel_nicht_zu_haben() {
    struct Locked(SoftKey, AtomicUsize);
    impl Signer for Locked {
        fn public_key(&self) -> std::result::Result<Vec<u8>, KeyError> { self.0.public_key() }
        fn sign(&self, d: &[u8]) -> std::result::Result<Vec<u8>, KeyError> { if self.1.fetch_add(1, Relaxed) == 0 { self.0.sign(d) } else { Err(KeyError) } }
    }
    let (far, me) = (someone(), Identity::load(Arc::new(Locked(SoftKey::new(Duration::ZERO), AtomicUsize::new(0))), None).unwrap());
    let (near, end) = tokio::io::duplex(64 * 1024);
    // Diese Gegenstelle verlangt unser Zertifikat
    let serve = async {
        let roots = rustls::RootCertStore { roots: vec![rustls::pki_types::TrustAnchor { subject: vec![0x30, 0].into(), subject_public_key_info: vec![0x30, 0].into(), name_constraints: None }] };
        let auth = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider()).build().unwrap();
        let mut c = rustls::ServerConfig::builder_with_provider(provider()).with_protocol_versions(&[&rustls::version::TLS13]).unwrap().with_client_cert_verifier(auth)
            .with_single_cert(vec![far.cert.clone().into()], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(far.key.clone()))).unwrap();
        c.alpn_protocols = vec![b"h2".to_vec()];
        let _ = tokio_rustls::TlsAcceptor::from(Arc::new(c)).accept(end).await;
    };
    assert_eq!(tokio::join!(secure(near, &me, far.id), serve).0.err(), Some(TunnelError::Key));
}

/* ---------------------------------------------------------------- Proxy */

#[derive(Default)]
struct Quiet(Mutex<Vec<Msg>>);
impl Events for Quiet { fn changed(&self) {} fn message(&self, _k: MessageKind, t: Msg) { self.0.lock().unwrap().push(t); } }
fn hub(name: &str) -> (Hub, PathBuf) {
    let dir = std::env::temp_dir().join(format!("wb-feind-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let hub = Hub::new(Options {
        dir: dir.clone(), vault_key: [3; 32], device_name: "Handy".into(), signer: Arc::new(SoftKey::new(Duration::ZERO)), events: Arc::new(Quiet::default()), runtime: tokio::runtime::Handle::current(), tls: None,
        times: Times { first: Duration::from_millis(10), max: Duration::from_millis(50), ..Times::default() },
        standard: Standard::default(),
    }).unwrap();
    hub.start();
    (hub, dir)
}
type Ws = WebSocketStream<TcpStream>;
/// Ein Proxy, dessen Benehmen `act` bestimmt. Liefert einen Link dorthin; der Einladende darin ist erfunden
async fn proxy<F: Future<Output = ()> + Send + 'static>(act: impl Fn(TcpStream, usize) -> F + Send + 'static) -> (String, DeviceId) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (port, far) = (l.local_addr().unwrap().port(), someone().id);
    tokio::spawn(async move { for n in 0.. { let Ok((s, _)) = l.accept().await else { return }; tokio::spawn(act(s, n)); } });
    let data = [&[1u8][..], &[5; 16], &[6; 32], far.bytes()].concat();
    (format!("http://127.0.0.1:{port}/koppeln#{}", b64(&data)), far)
}
async fn ws(s: TcpStream) -> Option<Ws> { accept_async_with_config(s, Some(WebSocketConfig::default().max_message_size(None).max_frame_size(None))).await.ok() }
fn text(v: Value) -> Message { Message::text(v.to_string()) }
fn question() -> Message { text(json!({ "t": "frage", "v": 1, "nonce": "A".repeat(43) })) }
async fn close(w: &mut Ws, code: u16) { let _ = w.send(Message::Close(Some(CloseFrame { code: code.into(), reason: "x".into() }))).await; while let Some(Ok(_)) = w.next().await {} }
async fn login(s: TcpStream) -> Option<Ws> {
    let mut w = ws(s).await?;
    w.send(question()).await.ok()?;
    let m: Value = serde_json::from_str(w.next().await?.ok()?.to_text().ok()?).ok()?;
    assert_eq!((m["t"].as_str(), m.get("zugang")), (Some("anmeldung"), None));
    w.send(text(json!({ "t": "willkommen" }))).await.ok()?;
    Some(w)
}

/// Jeder Grund, aus dem ein Proxy ablehnt, kommt mit seiner eigenen Meldung an
#[tokio::test(flavor = "multi_thread")]
async fn gruende_des_proxys() {
    for (code, want) in [(4001, "Duplicate"), (4002, "Refused"), (4003, "Version"), (4004, "Busy"), (4005, "Refused"), (4008, "CodeNeeded"), (1006, "Unreachable"), (4999, "Unreachable")] {
        let (link, _) = proxy(move |s, _| async move { if let Some(mut w) = ws(s).await { let _ = w.send(question()).await; close(&mut w, code).await; } }).await;
        let (h, dir) = hub(&format!("grund-{code}"));
        assert_eq!(h.join(&link).await.unwrap_err().msg.key(), format!("remote.relay{want}"), "{code}");
        assert!(h.peers().is_empty() && h.pairing().is_none());
        h.close();
        let _ = std::fs::remove_dir_all(dir);
    }
    for (status, want) in [("404 Not Found", "NotProxy"), ("200 OK", "NotProxy"), ("429 Too Many Requests", "Busy"), ("503 Service Unavailable", "Busy"), ("500 Oops", "Unreachable"), ("302 Found\r\nLocation: http://127.0.0.1:1/", "NotProxy")] {
        let (link, _) = proxy(move |mut s, _| async move { let _ = s.read(&mut [0; 2048]).await; let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await; let _ = s.shutdown().await; }).await;
        let (h, dir) = hub(&format!("status-{}", &status[..3]));
        assert_eq!(h.join(&link).await.unwrap_err().msg.key(), format!("remote.relay{want}"), "{status}");
        h.close();
        let _ = std::fs::remove_dir_all(dir);
    }
    // Eine neuere Sprache
    let (link, _) = proxy(|s, _| async move { if let Some(mut w) = ws(s).await { let _ = w.send(text(json!({ "t": "frage", "v": 2, "nonce": "A".repeat(43) }))).await; while let Some(Ok(_)) = w.next().await {} } }).await;
    let (h, dir) = hub("neuer");
    assert_eq!(h.join(&link).await.unwrap_err().msg.key(), "remote.relayVersion");
    h.close();
    let _ = std::fs::remove_dir_all(dir);
}

/// Er lässt sich nicht zu einer zweiten Unterschrift bewegen und bekommt nichts zu sehen, bevor er sich vorgestellt hat
#[tokio::test(flavor = "multi_thread")]
async fn eine_unterschrift_je_verbindung() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let g = got.clone();
    let (link, _) = proxy(move |s, n| { let g = g.clone(); async move {
        let Some(mut w) = ws(s).await else { return };
        if n > 0 { return close(&mut w, 4002).await; }
        assert!(tokio::time::timeout(Duration::from_millis(300), w.next()).await.is_err(), "ungefragt gesprochen");
        for _ in 0..5 { let _ = w.send(question()).await; }
        while let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_millis(500), w.next()).await { if m.is_text() { g.lock().unwrap().push(m.to_string()); } }
        close(&mut w, 4002).await;
    } }).await;
    let (h, dir) = hub("unterschrift");
    assert_eq!(h.join(&link).await.unwrap_err().msg.key(), "remote.relayRefused");
    let got = got.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "{} Nachrichten", got.len());
    let m: Value = serde_json::from_str(&got[0]).unwrap();
    assert_eq!(m.as_object().unwrap().keys().collect::<Vec<_>>(), ["host", "id", "sig", "spki", "t", "v"], "und darin steht nichts weiter");
    h.close();
    let _ = std::fs::remove_dir_all(dir);
}

/// Er setzt sich selbst ans Ende der Leitung, statt zu vermitteln
#[tokio::test(flavor = "multi_thread")]
async fn proxy_mischt_sich_ein() {
    let mallory = Arc::new(someone());
    let (link, _) = proxy(move |s, _| { let mallory = mallory.clone(); async move {
        let mut head = [0; 64];
        let n = s.peek(&mut head).await.unwrap();
        if head[..n].starts_with(b"GET /leitung/") {
            let Some(mut w) = ws(s).await else { return };
            let _ = w.send(Message::text("los")).await;
            // Die WebSocket-Stücke werden wieder ein Strom, darauf spricht er TLS mit seinem eigenen Ausweis
            let (near, end) = tokio::io::duplex(64 * 1024);
            let (mut r, mut o) = tokio::io::split(near);
            let pump = async { let mut b = [0; 4096]; loop { tokio::select! { m = w.next() => match m { Some(Ok(Message::Binary(d))) => { let _ = o.write_all(&d).await; } Some(Ok(_)) => {} _ => return }, n = r.read(&mut b) => match n { Ok(n) if n > 0 => { let _ = w.send(Message::binary(b[..n].to_vec())).await; } _ => return } } } };
            tokio::join!(pump, accept(end, &mallory, &mallory.cert, true, "h2", &[1]));
        } else if let Some(mut w) = login(s).await {
            while let Some(Ok(m)) = w.next().await {
                let Ok(v) = serde_json::from_str::<Value>(m.to_text().unwrap_or_default()) else { continue };
                if v["t"] == "einladungWaehlen" { let _ = w.send(text(json!({ "t": "leitung", "n": v["n"], "id": "a".repeat(52), "key": "B".repeat(43) }))).await; }
            }
        }
    } }).await;
    let (h, dir) = hub("dazwischen");
    assert_eq!(h.join(&link).await.unwrap_err().msg.key(), "remote.errPairProof");
    assert!(h.peers().is_empty() && h.pairing().is_none());
    h.close();
    let _ = std::fs::remove_dir_all(dir);
}

/// Schickt nach dem Willkommen alles Mögliche, auch viel zu Großes. Der Hub bleibt ansprechbar, versucht es weiter und nimmt nichts davon an
#[tokio::test(flavor = "multi_thread")]
async fn proxy_schickt_unsinn() {
    use proptest::{strategy::{Strategy, ValueTree}, test_runner::TestRunner};
    let runner = Arc::new(Mutex::new(TestRunner::deterministic()));
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    let (link, far) = proxy(move |s, n| { let (runner, c) = (runner.clone(), c.clone()); async move {
        let Some(mut w) = login(s).await else { return };
        c.fetch_add(1, Relaxed);
        let mut d = Dice::new(n as u64 + 1);
        for _ in 0..300 {
            let v = crate::tests::junk().new_tree(&mut runner.lock().unwrap()).unwrap().current();
            let m = match d.roll(9) { 0 => Message::binary(v.to_string().into_bytes()), 1 => text(json!({ "t": "da", "ids": v })), 2 => text(json!({ "t": "getrennt", "id": v })), 3 => text(json!({ "t": "fehler", "n": d.roll(9), "code": v })), 4 => text(json!({ "t": "leitung", "n": d.roll(9), "id": "a".repeat(52), "key": v })), 5 => text(json!({ "t": "anwesend", "id": "a".repeat(52), "da": v })), _ => text(v) };
            if w.send(m).await.is_err() { return; }
        }
        // Mehr, als je eine Nachricht sein darf: Das muss die Verbindung kosten, nicht den Speicher
        let _ = w.send(Message::text("x".repeat(5_000_000))).await;
        assert!(tokio::time::timeout(Duration::from_secs(5), async { while let Some(Ok(_)) = w.next().await {} }).await.is_ok(), "nach einer übergroßen Nachricht noch verbunden");
    } }).await;
    let (h, dir) = hub("unsinn");
    for _ in 0..15 {
        let e = tokio::time::timeout(Duration::from_secs(40), h.join(&link)).await.expect("hängt").unwrap_err();
        assert!(e.msg.key().starts_with("remote."), "{e}");
        assert!(h.peers().is_empty() && h.check_link(&link).is_ok_and(|l| l.peer == far.key()));
    }
    assert!(count.load(Relaxed) >= 5, "{} Verbindungen", count.load(Relaxed));
    h.close();
    let _ = std::fs::remove_dir_all(dir);
}
