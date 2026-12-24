//! Angriffe auf die Leitung, mit laufendem Code. Jeder Test verlangt das sichere Verhalten und belegt, dass ein Angriff nicht geht.
use std::{collections::HashMap, path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed}}, time::{Duration, Instant}};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use h2::server::SendResponse;
use http::Response;
use proptest::prelude::*;
use serde_json::{Value, json};
use tokio::{io::{AsyncReadExt, AsyncWriteExt, DuplexStream}, net::TcpListener, sync::{mpsc, oneshot}};
use tokio_tungstenite::tungstenite::{Message, handshake::server::{Request, Response as Reply}, protocol::CloseFrame};
use tokio_util::sync::CancellationToken;

use crate::{client::*, hub::*, ident::*, msg::Msg, pairing::*, parting::{Parting, proves}, proto, routes, state::*, store::Store, tls::{TunnelError, secure}, wire::{Joiner, Torn, Wire, mend, push}};

fn folder(name: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("wb-angriff-{}-{name}", std::process::id())); let _ = std::fs::remove_dir_all(&d); d }
async fn wait(ms: u64) { tokio::time::sleep(Duration::from_millis(ms)).await; }
async fn until(ms: u64, mut ok: impl FnMut() -> bool) -> bool { let end = Instant::now() + Duration::from_millis(ms); while !ok() { if Instant::now() > end { return false; } wait(5).await; } true }
/// Arbeitsspeicher dieses Prozesses in MB. Ohne `unsafe` sagt es nur ein anderer. Unter Windows ist das ein Helfer, der auf Zuruf antwortet: Ein eigener Aufruf je Messung dauerte dort länger als die Spitze, um die es geht
#[cfg(windows)]
fn memory() -> u64 {
    use std::{io::{BufRead, BufReader, Write}, process::{Child, ChildStdout, Command, Stdio}, sync::LazyLock};
    static HELPER: LazyLock<Mutex<(Child, BufReader<ChildStdout>)>> = LazyLock::new(|| {
        let script = format!("$p = [Diagnostics.Process]::GetProcessById({}); while ($null -ne [Console]::In.ReadLine()) {{ $p.Refresh(); [Console]::Out.WriteLine($p.WorkingSet64) }}", std::process::id());
        let mut c = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let out = c.stdout.take().unwrap();
        Mutex::new((c, BufReader::new(out)))
    });
    let (mut h, mut said) = (HELPER.lock().unwrap(), String::new());
    h.0.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    h.1.read_line(&mut said).unwrap();
    said.trim().parse::<u64>().unwrap() >> 20
}
#[cfg(not(windows))]
fn memory() -> u64 { let o = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap(); String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().unwrap() / 1024 }
/// Startet den Test noch einmal für sich: Freigegebenen Speicher behält der Prozess, und der nächste Test sähe seinen eigenen Verbrauch dann nicht
fn alone(name: &str) -> bool {
    if std::env::var_os("WB_ALLEIN").is_some() { return true; }
    let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &format!("angriff::{name}"), "--nocapture"]).env("WB_ALLEIN", "1").output().unwrap();
    let said = String::from_utf8_lossy(&o.stdout).into_owned();
    println!("{}", said.lines().filter(|l| l.contains(" MB")).collect::<Vec<_>>().join("\n"));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    false
}
/// Höchster Wert, solange `f` läuft
async fn peak<T>(f: impl Future<Output = T>) -> (T, u64) {
    let (stop, top) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
    let before = memory();
    let (s, t) = (stop.clone(), top.clone());
    let watch = std::thread::spawn(move || while !s.load(Relaxed) { t.fetch_max(memory(), Relaxed); std::thread::sleep(Duration::from_millis(5)); });
    let r = f.await;
    stop.store(true, Relaxed);
    watch.join().unwrap();
    (r, top.load(Relaxed).saturating_sub(before))
}

/* ---------------------------------------------------------------- Ein Proxy in fremder Hand */

type Script = Arc<dyn Fn(&Value, &mpsc::UnboundedSender<Value>) + Send + Sync>;
struct Evil { url: String, heard: Arc<Mutex<Vec<Value>>>, visits: Arc<AtomicUsize>, say: Arc<Mutex<Option<mpsc::UnboundedSender<Value>>>> }
impl Evil {
    /// Beherrscht die Anmeldung; auf alles danach antwortet das Drehbuch
    async fn start(script: Script) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let e = Self { url: format!("http://{}", l.local_addr().unwrap()), heard: Arc::default(), visits: Arc::default(), say: Arc::default() };
        let (heard, visits, say) = (e.heard.clone(), e.visits.clone(), e.say.clone());
        tokio::spawn(async move { while let Ok((c, _)) = l.accept().await {
            visits.fetch_add(1, Relaxed);
            let (heard, say, script) = (heard.clone(), say.clone(), script.clone());
            tokio::spawn(async move {
                let mut line = false;
                let route = |q: &Request, a: Reply| { line = q.uri().path().starts_with(proto::LINE); Ok(a) };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(c, route).await else { return };
                // Auf einer Leitung hebt hier nie jemand ab
                if line { wait(50).await; let _ = ws.send(Message::Close(Some(CloseFrame { code: proto::close::NOT_PICKED.into(), reason: Default::default() }))).await; return; }
                let _ = ws.send(Message::text(json!({ "t": "frage", "v": 1, "nonce": "n".repeat(43) }).to_string())).await;
                let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
                loop {
                    tokio::select! {
                        m = ws.next() => {
                            let Some(Ok(m)) = m else { return };
                            let Message::Text(t) = m else { continue };
                            let v: Value = serde_json::from_str(&t).unwrap();
                            heard.lock().unwrap().push(v.clone());
                            if v["t"] == "anmeldung" { *say.lock().unwrap() = Some(tx.clone()); let _ = tx.send(json!({ "t": "willkommen" })); } else { script(&v, &tx); }
                        }
                        Some(v) = rx.recv() => if ws.send(Message::text(v.to_string())).await.is_err() { return; }
                    }
                }
            });
        } });
        e
    }
    fn say(&self, v: Value) { self.say.lock().unwrap().as_ref().unwrap().send(v).unwrap(); }
    fn count(&self, t: &str) -> usize { self.heard.lock().unwrap().iter().filter(|v| v["t"] == t).count() }
}
fn plain() -> Arc<rustls::ClientConfig> { Arc::new(rustls::ClientConfig::builder_with_provider(crate::tls::provider()).with_safe_default_protocol_versions().unwrap().with_root_certificates(rustls::RootCertStore::empty()).with_no_client_auth()) }
struct Quiet;
impl Events for Quiet { fn changed(&self) {} fn message(&self, _k: MessageKind, _m: Msg) {} }
/// Ein Handy, das mit `peer` über diesen Proxy schon gekoppelt ist
fn phone(dir: &std::path::Path, peers: Value, codes: Value) -> Hub { phone_at(dir, peers, codes, Standard::default()) }
fn phone_at(dir: &std::path::Path, peers: Value, codes: Value, standard: Standard) -> Hub {
    let s = Store::new(dir, &[7; 32]).unwrap();
    s.write("kopplungen.wbk", json!({ "v": 1, "peers": peers, "codes": codes }).to_string().as_bytes()).unwrap();
    let hub = Hub::new(Options { dir: dir.to_path_buf(), vault_key: [7; 32], device_name: "Handy".into(), signer: Arc::new(SoftKey::new(Duration::ZERO)), events: Arc::new(Quiet), runtime: tokio::runtime::Handle::current(), tls: Some(plain()), times: Times { first: Duration::from_millis(40), max: Duration::from_millis(400), ..Times::default() }, standard }).unwrap_or_else(|e| panic!("{e}"));
    hub.start();
    hub
}
fn someone() -> DeviceId { DeviceId::from_bytes(random()) }

/// Der Proxy allein, ohne jeden Schlüssel, darf keine Kopplung aufheben: sonst wäre der Eintrag tot und der letzte Stand vom Gerät gelöscht.
/// Bewiesen ist das Nein im Tunnel (`TunnelError::Refused`) und eine unterschriebene Trennung (`parting.rs`).
#[tokio::test(flavor = "multi_thread")]
async fn der_proxy_allein_hebt_keine_kopplung_auf() {
    let (dir, id) = (folder("getrennt"), someone());
    let proxy = Evil::start(Arc::new(|v, tx| if v["t"] == "erlaubt" { let _ = tx.send(json!({ "t": "da", "ids": [] })); })).await;
    let file = dir.join(format!("stand-{}.wbk", id.key()));
    Store::new(&dir, &[7; 32]).unwrap().write(&format!("stand-{}.wbk", id.key()), b"{}").unwrap();
    let hub = phone(&dir, json!([{ "id": id.to_string(), "their_name": "Büro", "proxy": proxy.url }]), json!({}));
    assert!(until(5000, || proxy.count("erlaubt") > 0).await);
    assert!(file.exists() && hub.peers()[0].status != PeerStatus::Removed);
    proxy.say(json!({ "t": "getrennt", "id": id.to_string() }));
    assert!(until(3000, || hub.peers()[0].said_removed).await);
    let (status, there) = (hub.peers()[0].status, file.exists());
    println!("nach einer Zeile vom Proxy: {status:?}, letzter Stand noch da: {there}");
    hub.close();
    assert!(status != PeerStatus::Removed && there, "eine unbewiesene Nachricht hat die Kopplung beendet");
    assert_eq!(proxy.count("quittung"), 0, "was nicht gilt, wird nicht quittiert");
}

/// Erfundene, vertauschte, fremde und alte Trennungen. Danach wirkt die echte, und gelöscht wird erst jetzt
#[tokio::test(flavor = "multi_thread")]
async fn nur_die_gegenstelle_selbst_kann_trennen() {
    let new = || Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap();
    let (far, thief, dir) = (new(), new(), folder("beweise"));
    let since = now_ms();
    let proxy = Evil::start(Arc::new(|v, tx| if v["t"] == "erlaubt" { let _ = tx.send(json!({ "t": "da", "ids": [] })); })).await;
    let file = dir.join(format!("stand-{}.wbk", far.id.key()));
    Store::new(&dir, &[7; 32]).unwrap().write(&format!("stand-{}.wbk", far.id.key()), b"{}").unwrap();
    let hub = phone(&dir, json!([{ "id": far.id.to_string(), "their_name": "Büro", "proxy": proxy.url, "pairing": "zwei", "since": since }]), json!({}));
    assert!(until(5000, || proxy.count("erlaubt") > 0).await);
    let me = hub.device().id;
    let prove = |by: &Identity, to: &str, pairing: &str, at: i64| Parting { id: to.into(), proxy: String::new(), pairing: pairing.into(), at }.prove(by).unwrap();
    let good = prove(&far, &me, "zwei", since - 86_400_000); // Mit Nummer zählt die Uhr nicht
    let part = |n: usize, with: &str| { let mut p: Vec<&str> = good.split('.').collect(); p[n] = with; p.join(".") };
    let other = prove(&thief, &me, "zwei", since + 5);
    let lies = [
        ("erfunden", part(3, &"A".repeat(86))), ("fremder Schlüssel", other.clone()), ("fremde Unterschrift", part(3, other.rsplit('.').next().unwrap())), ("vertauscht", prove(&far, &far.id.to_string(), "zwei", since + 5)),
        ("für einen anderen", prove(&far, &thief.id.to_string(), "zwei", since + 5)), ("alte Kopplung", prove(&far, &me, "eins", since + 5)), ("alt, mit neuer Nummer", { let old = prove(&far, &me, "eins", since + 5); old.replace(".eins.", ".zwei.") }),
        ("alt, ohne Nummer", prove(&far, &me, "", since)), ("Nummer weggelassen", part(1, "")), ("Zeitpunkt geändert", part(0, "5")), ("leer", String::new()), ("Punkte", "...".into()), ("Unsinn", "1.2.3.4".into()), ("zu lang", good.clone() + "." + &"A".repeat(5000)), ("Vorzeichen", part(0, "+5")),
    ];
    for (why, proof) in &lies {
        proxy.say(json!({ "t": "getrennt", "id": far.id.to_string(), "beweis": proof }));
        wait(40).await;
        assert!(hub.peers()[0].status != PeerStatus::Removed && file.exists(), "{why}");
    }
    assert!(hub.peers()[0].said_removed && proxy.count("quittung") == 0);
    proxy.say(json!({ "t": "getrennt", "id": far.id.to_string(), "beweis": good }));
    assert!(until(5000, || hub.peers()[0].status == PeerStatus::Removed && !file.exists() && proxy.count("quittung") == 1).await);
    assert!(!hub.peers()[0].said_removed);
    hub.close();
    // Fehlt eine der beiden Nummern, entscheidet der Zeitpunkt
    let to = DeviceId::parse(&me).unwrap();
    for (theirs, mine) in [("", "zwei"), ("zwei", ""), ("", "")] { for (at, ok) in [(since, false), (since + 1, true)] { assert_eq!(proves(&prove(&far, &me, theirs, at), far.id, to, mine, since), ok); } }
}

/// Behauptet der Proxy es nur, solange sie weg ist, geht es danach von selbst weiter: nach „da“ und nach einer neuen Anmeldung ohne die Behauptung
#[tokio::test(flavor = "multi_thread")]
async fn eine_falsche_trennung_heilt_von_selbst() {
    let (dir, id) = (folder("heilt"), someone());
    let proxy = Evil::start(Arc::new(|v, tx| match v["t"].as_str().unwrap() {
        "erlaubt" => { let _ = tx.send(json!({ "t": "da", "ids": [] })); }
        "waehlen" => { let _ = tx.send(json!({ "t": "fehler", "n": v["n"], "code": "nichtGekoppelt" })); }
        _ => {}
    })).await;
    let hub = phone(&dir, json!([{ "id": id.to_string(), "proxy": proxy.url }]), json!({}));
    let said = || hub.peers()[0].said_removed;
    assert!(until(5000, || proxy.count("erlaubt") > 0).await);
    let lie = || proxy.say(json!({ "t": "getrennt", "id": id.to_string() }));
    lie();
    assert!(until(3000, said).await);
    proxy.say(json!({ "t": "anwesend", "id": id.to_string(), "da": true }));
    assert!(until(3000, || !said() && proxy.count("waehlen") > 0).await, "„da“ zählt wieder, und es wird gewählt");
    lie();
    assert!(until(3000, said).await);
    wait(1500).await; // was noch unterwegs war
    let dials = proxy.count("waehlen");
    wait(3000).await;
    assert_eq!(proxy.count("waehlen"), dials, "im Zweifel nur selten");
    hub.pause();
    wait(200).await;
    let (visits, lists) = (proxy.visits.load(Relaxed), proxy.count("erlaubt"));
    hub.resume();
    assert!(until(5000, || proxy.visits.load(Relaxed) > visits && proxy.count("erlaubt") > lists && !said()).await, "nach neuer Anmeldung müsste er es noch einmal sagen");
    hub.close();
}

/// „Sie ist da“ setzt den Abstand zwischen zwei Anwahlen außer Kraft: Der Proxy lässt das Handy wählen, so oft er will
#[tokio::test(flavor = "multi_thread")]
async fn der_proxy_bestimmt_wie_oft_das_handy_waehlt() {
    let run = async |spur: bool| {
        let (dir, id) = (folder(if spur { "hetzen" } else { "ruhig" }), someone());
        let me = id.to_string();
        let proxy = Evil::start(Arc::new(move |v, tx| match v["t"].as_str().unwrap() {
            "erlaubt" => { let _ = tx.send(json!({ "t": "da", "ids": [me] })); }
            "waehlen" => { let _ = tx.send(json!({ "t": "fehler", "n": v["n"], "code": "abgelehnt" })); }
            _ => {}
        })).await;
        let hub = phone(&dir, json!([{ "id": id.to_string(), "proxy": proxy.url }]), json!({}));
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end { wait(5).await; if spur && proxy.count("waehlen") > 0 { proxy.say(json!({ "t": "anwesend", "id": id.to_string(), "da": true })); } }
        hub.close();
        proxy.count("waehlen")
    };
    let (calm, spurred) = (run(false).await, run(true).await);
    println!("Anwahlen in 5 s: {calm} von selbst, {spurred} wenn der Proxy drängt");
    assert!(spurred < calm * 3, "{spurred} statt {calm}");
}

/// „Niemand hebt ab“ heißt nicht „weg“: Hält der Proxy eine tote Verbindung noch für lebendig, sagt er nicht, wenn sie wirklich wiederkommt. Dann hilft nur der nächste Versuch.
#[tokio::test(flavor = "multi_thread")]
async fn hebt_niemand_ab_kommt_der_naechste_versuch_bald() {
    let (id, start) = (someone(), Instant::now());
    let (me, times) = (id.to_string(), Arc::new(Mutex::new(vec![])));
    let t = times.clone();
    let proxy = Evil::start(Arc::new(move |v, tx| match v["t"].as_str().unwrap() {
        "erlaubt" => { let _ = tx.send(json!({ "t": "da", "ids": [me] })); }
        "waehlen" => { t.lock().unwrap().push(start.elapsed()); let _ = tx.send(json!({ "t": "leitung", "n": v["n"], "id": me, "key": "k".repeat(43) })); }
        _ => {}
    })).await;
    let hub = phone(&folder("hebt-nicht-ab"), json!([{ "id": id.to_string(), "proxy": proxy.url }]), json!({}));
    let often = until(20_000, || times.lock().unwrap().len() >= 4).await;
    println!("gewählt nach {:?}", times.lock().unwrap());
    assert!(!hub.settled(), "der Proxy hält sie für da");
    hub.close();
    assert!(often, "erst nach einer Minute wieder");
}

/// Ein Link nennt einen fremden Proxy: Ansehen allein geht nie ins Netz, und der gemerkte Zugangscode eines anderen Proxys geht nie mit
#[tokio::test(flavor = "multi_thread")]
async fn fremder_proxy_im_link_erfaehrt_keinen_code() {
    let dir = folder("link");
    let foreign = Evil::start(Arc::new(|v, tx| if v["t"] == "einladungWaehlen" { let _ = tx.send(json!({ "t": "fehler", "n": v["n"], "code": "einladungUnbekannt" })); })).await;
    let own = Evil::start(Arc::new(|_, _| {})).await;
    let mut codes = serde_json::Map::new();
    codes.insert(own.url.clone(), "Werkstatt-7319!".into());
    let hub = phone(&dir, json!([]), Value::Object(codes));
    let link = |proxy: &str, host: &str| format!("{}/koppeln#{}", proxy.replace("127.0.0.1", host), b64(&[&[1][..], &[5; 16], &[6; 32], someone().bytes()].concat()));
    for l in [link(&foreign.url, "127.0.0.1"), format!("werkbank://koppeln/{}", link(&foreign.url, "127.0.0.1").replace("http://", "").replace("/koppeln", "")), "werkbank://koppeln/".into(), "werkbank://koppeln".into(), "werkbank://call/openShell?x=1".into()] { let _ = hub.check_link(&l); }
    wait(500).await;
    assert_eq!((foreign.visits.load(Relaxed), own.visits.load(Relaxed), hub.pairing()), (0, 0, None), "Prüfen geht nicht ins Netz und fängt nichts an");
    for host in ["127.0.0.1", "localhost"] {
        let e = hub.join(&link(&foreign.url, host)).await.unwrap_err();
        assert_eq!(e.msg.key(), "remote.errLinkExpired");
        // Derselbe Rechner unter anderem Namen oder Port ist ein anderer Proxy
        let _ = tokio::time::timeout(Duration::from_secs(1), hub.join(&link(&own.url, "localhost"))).await;
        hub.cancel_pairing();
    }
    for p in [&foreign, &own] { for v in p.heard.lock().unwrap().iter() { assert!(v.get("zugang").is_none(), "Zugangscode an einen fremden Proxy: {}", v["host"]); } }
    assert!(foreign.count("anmeldung") >= 2 && own.count("anmeldung") >= 1, "die Prüfung hat etwas geprüft");
    let before = foreign.visits.load(Relaxed);
    wait(1000).await;
    assert_eq!(foreign.visits.load(Relaxed), before, "danach gibt es keine Verbindung mehr dorthin");
    hub.close();
    let saved: Value = serde_json::from_slice(&Store::new(&dir, &[7; 32]).unwrap().read("kopplungen.wbk").unwrap().unwrap()).unwrap();
    assert_eq!((saved["peers"].as_array().unwrap().len(), saved["codes"].as_object().unwrap().len(), saved["farewell"].as_array().unwrap().len()), (0, 1, 0), "nichts bleibt zurück");
}

/// Der öffentliche Zugangscode geht von selbst nur an den Standardproxy und nur, wenn es keinen eigenen gibt; gespeichert wird er nie. Einen eigenen verdrängt dort kein Link
#[tokio::test(flavor = "multi_thread")]
async fn der_oeffentliche_code_gilt_nur_am_standardproxy() {
    const OPEN: &str = "Offen-fuer-alle-1";
    const OWN: &str = "Werkstatt-7319!";
    const OTHER: &str = "Aus-dem-Link-22";
    let gone: Script = Arc::new(|v, tx| if v["t"] == "einladungWaehlen" { let _ = tx.send(json!({ "t": "fehler", "n": v["n"], "code": "einladungUnbekannt" })); });
    let (home, foreign) = (Evil::start(gone.clone()).await, Evil::start(gone).await);
    let standard = Standard { proxy: home.url.clone(), code: OPEN.into() };
    let named = |v: &Value| [OPEN, OWN, OTHER].into_iter().find(|c| v["zugang"] == b64(&access_proof(c, v["host"].as_str().unwrap(), &"n".repeat(43), v["id"].as_str().unwrap()))).or(v.get("zugang").map(|_| "?"));
    // Wo, was gespeichert ist, was im Link steht; was der Proxy zu sehen bekommt, was gespeichert bleibt
    let cases = [
        (&home, "", "", Some(OPEN), ""), (&home, "", OPEN, Some(OPEN), ""), (&home, "", OTHER, Some(OTHER), ""), (&home, OPEN, "", Some(OPEN), ""),
        (&home, OWN, "", Some(OWN), OWN), (&home, OWN, OPEN, Some(OWN), OWN), (&home, OWN, OTHER, Some(OWN), OWN),
        (&foreign, "", "", None, ""), (&foreign, OWN, "", Some(OWN), OWN), (&foreign, OWN, OTHER, Some(OTHER), OWN),
    ];
    for (i, (at, saved, link, want, kept)) in cases.into_iter().enumerate() {
        let dir = folder(&format!("standard-{i}"));
        let mut codes = serde_json::Map::new();
        if !saved.is_empty() { codes.insert(at.url.clone(), saved.into()); }
        let hub = phone_at(&dir, json!([]), Value::Object(codes), standard.clone());
        let tail = if link.is_empty() { String::new() } else { format!("~{}", b64(&[&[link.len() as u8][..], &sha256(link.as_bytes())[..4], link.as_bytes()].concat())) };
        let link_there = format!("{}/koppeln#{}{tail}", at.url, b64(&[&[1][..], &[5; 16], &[6; 32], someone().bytes()].concat()));
        assert_eq!(hub.check_link(&link_there).unwrap().has_code, !link.is_empty() && link != OPEN, "{i}: was der Link mitbringt");
        at.heard.lock().unwrap().clear();
        assert_eq!(hub.join(&link_there).await.unwrap_err().msg.key(), "remote.errLinkExpired", "{i}");
        let seen: Vec<_> = at.heard.lock().unwrap().iter().filter(|v| v["t"] == "anmeldung").map(named).collect();
        assert_eq!(seen, [want], "{i}: was der Proxy sieht");
        // Irgendetwas ändern, damit gespeichert wird
        hub.set_device_name("Anders").unwrap();
        hub.close();
        let file: Value = serde_json::from_slice(&Store::new(&dir, &[7; 32]).unwrap().read("kopplungen.wbk").unwrap().unwrap()).unwrap();
        assert_eq!(file["codes"].get(&at.url).and_then(Value::as_str).unwrap_or_default(), kept, "{i}: was gespeichert bleibt");
    }
    // Eingetippt gilt dasselbe wie im Link, und der eigene ist danach weg
    let dir = folder("standard-getippt");
    let hub = phone_at(&dir, json!([]), json!({ home.url.clone(): OWN }), standard);
    hub.set_proxy_code(&home.url, OPEN).unwrap();
    hub.close();
    let file: Value = serde_json::from_slice(&Store::new(&dir, &[7; 32]).unwrap().read("kopplungen.wbk").unwrap().unwrap()).unwrap();
    assert_eq!(file["codes"], json!({}));
}
/// Was jede App mitbringt, ist eine brauchbare Adresse mit einem brauchbaren Code. Gewählt wird hier nichts
#[test]
fn der_mitgelieferte_standard_passt_zusammen() {
    let s = Standard::default();
    assert_eq!(proto::Proxy::parse(&s.proxy).unwrap().origin(), s.proxy);
    assert!(is_access_code(&s.code) && s.at("https://werkbank-proxy.ittrail.cloud"));
    for near in ["https://werkbank-proxy.ittrail.cloud:8443", "https://werkbank-proxy.ittrail.cloud.", "https://x.werkbank-proxy.ittrail.cloud", "https://werkbank-proxy.ittrail.cloud.example.org", "http://localhost:80"] { assert!(!s.at(proto::Proxy::parse(near).unwrap().origin()), "{near}"); }
    for same in ["werkbank-proxy.ittrail.cloud", "https://Werkbank-Proxy.ittrail.cloud:443/", "http://werkbank-proxy.ittrail.cloud"] { assert!(s.at(proto::Proxy::parse(same).unwrap().origin()), "{same}"); }
}

/// Schickt der Proxy, was ihm einfällt, passiert nichts als Lärm: keine Panik, keine fremde Kennung, keine Leitung, nach der niemand gefragt hat
#[tokio::test(flavor = "multi_thread")]
async fn unverlangtes_vom_proxy_tut_nichts() {
    let (dir, id, other) = (folder("unverlangt"), someone(), someone());
    let proxy = Evil::start(Arc::new(|v, tx| if v["t"] == "erlaubt" { let _ = tx.send(json!({ "t": "da", "ids": [] })); })).await;
    let hub = phone(&dir, json!([{ "id": id.to_string(), "proxy": proxy.url }]), json!({}));
    assert!(until(5000, || proxy.count("erlaubt") > 0).await);
    for v in [json!({ "t": "getrennt", "id": other.to_string() }), json!({ "t": "anwesend", "id": other.to_string(), "da": true }), json!({ "t": "da", "ids": [other.to_string()] }), json!({ "t": "anruf", "id": id.to_string(), "key": "k".repeat(43) }), json!({ "t": "leitung", "n": 1, "id": id.to_string(), "key": "k".repeat(43) }), json!({ "t": "leitung", "n": u64::MAX, "id": id.to_string(), "key": "../geraet" }), json!({ "t": "frage", "v": 1, "nonce": "m".repeat(43) }), json!({ "t": "willkommen" }), json!([]), json!({ "t": "fehler", "n": 1, "code": "offline" })] { proxy.say(v); }
    wait(700).await;
    assert_eq!((hub.peers().len(), hub.peers()[0].status, proxy.count("anmeldung"), proxy.count("waehlen"), proxy.visits.load(Relaxed)), (1, PeerStatus::Offline, 1, 0, 1));
    hub.close();
}

/* ---------------------------------------------------------------- Ziffern */

/// Der Mittelsmann hat den Link gegen seinen getauscht und lädt das Handy selbst ein. Auf der anderen Seite tritt er mit dem echten Link am PC bei und kennt darum dort schon
/// die Ziffern. Er bräuchte hier dieselben. Gezählt wird mit der letzten Ziffer (Glückstreffer 1 von 10), damit wenige tausend Versuche etwas sagen; mit allen sechs sind es 1 von 1.000.000.
#[test]
fn mittelsmann_kann_die_ziffern_nur_raten() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    rt.block_on(async {
        let (mitm, b, secret) = (someone(), someone(), random::<32>());
        let i = Invitation { proxy: proto::Proxy::parse("https://p.example").unwrap(), invite: String::new(), secret, peer: mitm, code: String::new() };
        let (runs, mut hits, mut blind, mut late) = (3000u32, 0, 0, 0);
        for n in 0..runs {
            let want = char::from(b'0' + (n % 10) as u8);
            let (mut far, near) = tokio::io::duplex(4096);
            let (i, shown, (_yes, answer)) = (i.clone(), Arc::new(Mutex::new(String::new())), oneshot::channel());
            let s = shown.clone();
            let run = tokio::spawn(async move { let _ = run_joiner(near, b, "Handy", &i, CancellationToken::new(), move |d, _| *s.lock().unwrap() = d, answer).await; });
            let mut join = vec![0; 3 + 64 + 5];
            far.read_exact(&mut join).await.unwrap();
            // Länger zu warten hilft ihm nicht: Mehr als die Prüfsumme verrät das Handy vorher nicht
            if n == 0 { let mut more = [0]; assert!(tokio::time::timeout(Duration::from_secs(10), far.read(&mut more)).await.is_err(), "das Handy deckt nichts auf, bevor er sich festlegt"); }
            // Bestes, was er hat: eine Zahl, die mit einem geratenen ZufallB passt. Die Prüfsumme sagt ihm bei jedem Versuch, dass er falsch rät
            let guess = random::<32>();
            assert_ne!(join[35..67], commit(&mitm, &b, &guess));
            let pick = (0..).map(|_| random::<32>()).find(|a| digits(&mitm, &b, a, &guess).ends_with(want)).unwrap();
            if digits(&mitm, &b, &pick, &guess).ends_with(want) { blind += 1; }
            let hello = [&proof(&secret, "einladung", &mitm, &b)[..], &pick, b"PC"].concat();
            far.write_all(&[&[2, 0, hello.len() as u8][..], &hello].concat()).await.unwrap();
            let mut reveal = vec![0; 35];
            far.read_exact(&mut reveal).await.unwrap();
            while shown.lock().unwrap().is_empty() { tokio::task::yield_now().await; }
            if shown.lock().unwrap().ends_with(want) { hits += 1; }
            // Gegenprobe: Mit aufgedecktem ZufallB träfe er immer. Eine zweite EINLADUNG nimmt das Handy aber nicht mehr
            let known: [u8; 32] = reveal[3..].try_into().unwrap();
            if (0..500).any(|_| digits(&mitm, &b, &random::<32>(), &known).ends_with(want)) { late += 1; }
            drop(far);
            run.await.unwrap();
        }
        println!("{runs} Versuche: {hits} Treffer mit der letzten Ziffer ({:.1} %), mit bekanntem Zufall wären es {late}", f64::from(hits) * 100.0 / f64::from(runs));
        assert_eq!(blind, runs);
        assert!((210..390).contains(&hits), "{hits} statt etwa 300");
        assert_eq!(late, runs);
    });
}
/// Nach den Ziffern lässt sich nichts mehr nachschieben, und ein Beweis oder eine Festlegung von anderswo passt nicht hierher
#[tokio::test(start_paused = true)]
async fn nach_den_ziffern_ist_nichts_mehr_zu_aendern() {
    let (a, b, secret) = (someone(), someone(), random::<32>());
    let i = Invitation { proxy: proto::Proxy::parse("https://p.example").unwrap(), invite: String::new(), secret, peer: a, code: String::new() };
    let hello = |role: &str, a: &DeviceId, b: &DeviceId, secret: &[u8; 32]| { let h = [&proof(secret, role, a, b)[..], &random::<32>(), b"PC"].concat(); [&[2, 0, h.len() as u8][..], &h].concat() };
    let good = hello("einladung", &a, &b, &secret);
    let run = async |sent: Vec<u8>| {
        let (mut far, near) = tokio::io::duplex(4096);
        far.write_all(&sent).await.unwrap();
        let (say, answer) = oneshot::channel();
        let seen = Arc::new(AtomicUsize::new(0));
        let s = seen.clone();
        // Der Mensch bestätigt sofort: Auch das darf nicht helfen
        let r = run_joiner(near, b, "Handy", &i, CancellationToken::new(), move |_, _| { s.fetch_add(1, Relaxed); let _ = say.send(true); }, answer).await;
        (r.map(|p| p.pending), seen.load(Relaxed))
    };
    assert_eq!(run([good.clone(), hello("einladung", &a, &b, &secret), vec![5, 0, 0]].concat()).await, (Err(PairError::Protocol), 1), "zweite EINLADUNG");
    assert_eq!(run([good.clone(), vec![5, 0, 0]].concat()).await, (Err(PairError::Protocol), 1), "SPEICHERN, bevor das Ja hinausging");
    for bad in [hello("beitritt", &a, &b, &secret), hello("einladung", &b, &a, &secret), hello("einladung", &a, &someone(), &secret), hello("einladung", &someone(), &b, &secret), hello("einladung", &a, &b, &random())] { assert_eq!(run(bad).await, (Err(PairError::BadProof), 0)); }
    let r = random::<32>();
    assert!(commit(&a, &b, &r) != commit(&b, &a, &r) && commit(&a, &b, &r) != commit(&a, &someone(), &r), "die Festlegung gilt nur für diese beiden");
    assert!(digits(&a, &b, &r, &r) != digits(&b, &a, &r, &r) || digits(&a, &b, &r, &[1; 32]) != digits(&b, &a, &r, &[1; 32]), "die Ziffern hängen an beiden Kennungen");
}

/* ---------------------------------------------------------------- TLS */

#[derive(Debug)]
struct Pen(Hand);
#[derive(Clone)]
struct Hand(Arc<dyn Signer>);
impl std::fmt::Debug for Hand { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Stift") } }
impl rustls::sign::SigningKey for Pen {
    fn choose_scheme(&self, _o: &[rustls::SignatureScheme]) -> Option<Box<dyn rustls::sign::Signer>> { Some(Box::new(Pen(self.0.clone()))) }
    fn algorithm(&self) -> rustls::SignatureAlgorithm { rustls::SignatureAlgorithm::ECDSA }
}
impl rustls::sign::Signer for Pen {
    fn sign(&self, m: &[u8]) -> std::result::Result<Vec<u8>, rustls::Error> { self.0.0.sign(m).map_err(|_| rustls::Error::General("weg".into())) }
    fn scheme(&self) -> rustls::SignatureScheme { rustls::SignatureScheme::ECDSA_NISTP256_SHA256 }
}
/// Nimmt jedes Clientzertifikat und prüft nur die Unterschrift, wie die Werkbank
#[derive(Debug)]
struct Anyone;
impl rustls::server::danger::ClientCertVerifier for Anyone {
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] { &[] }
    fn verify_client_cert(&self, _c: &rustls::pki_types::CertificateDer<'_>, _i: &[rustls::pki_types::CertificateDer<'_>], _n: rustls::pki_types::UnixTime) -> std::result::Result<rustls::server::danger::ClientCertVerified, rustls::Error> { Ok(rustls::server::danger::ClientCertVerified::assertion()) }
    fn verify_tls12_signature(&self, _m: &[u8], _c: &rustls::pki_types::CertificateDer<'_>, _d: &rustls::DigitallySignedStruct) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> { Ok(rustls::client::danger::HandshakeSignatureValid::assertion()) }
    fn verify_tls13_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> { rustls::crypto::verify_tls13_signature(m, c, d, &crate::tls::provider().signature_verification_algorithms) }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> { vec![rustls::SignatureScheme::ECDSA_NISTP256_SHA256] }
}
pub(crate) struct Shop { pub cert: Vec<u8>, pub key: Arc<dyn Signer>, pub versions: Vec<&'static rustls::SupportedProtocolVersion>, pub alpn: Vec<Vec<u8>>, pub first: Vec<u8> }
impl Shop {
    pub fn config(&self) -> Arc<rustls::ServerConfig> {
        let mut c = rustls::ServerConfig::builder_with_provider(crate::tls::provider()).with_protocol_versions(&self.versions).unwrap().with_client_cert_verifier(Arc::new(Anyone))
            .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(rustls::sign::CertifiedKey::new(vec![self.cert.clone().into()], Arc::new(Pen(Hand(self.key.clone())))))));
        c.alpn_protocols = self.alpn.clone();
        c.send_tls13_tickets = 4;
        Arc::new(c)
    }
}
/// Verbindet das Handy damit. Dazu, ob der Server eine Wiederaufnahme gesehen hat
async fn shake(config: Arc<rustls::ServerConfig>, first: Vec<u8>, me: &Identity, peer: DeviceId) -> (std::result::Result<(), TunnelError>, Option<rustls::HandshakeKind>) {
    let (near, far) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move {
        let mut s = tokio_rustls::TlsAcceptor::from(config).accept(far).await.ok()?;
        let kind = s.get_ref().1.handshake_kind();
        let _ = s.write_all(&first).await;
        let _ = s.flush().await;
        wait(100).await;
        kind
    });
    let r = secure(near, me, peer).await.map(|_| ());
    (r, server.await.unwrap())
}
#[tokio::test(flavor = "multi_thread")]
async fn tls_nimmt_nur_die_eine_gegenstelle() {
    let (me, far, thief) = (Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap(), Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap(), Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap());
    let shop = |cert: &Identity, key: &Identity| Shop { cert: cert.cert.clone(), key: key.signer.clone(), versions: vec![&rustls::version::TLS13], alpn: vec![b"h2".to_vec()], first: vec![1] };
    let go = async |s: Shop| shake(s.config(), s.first.clone(), &me, far.id).await.0;
    assert_eq!(go(shop(&far, &far)).await, Ok(()));
    assert_eq!(go(shop(&thief, &thief)).await, Err(TunnelError::WrongPeer), "fremdes Zertifikat");
    assert_eq!(go(shop(&far, &thief)).await, Err(TunnelError::Tls), "richtiges Zertifikat, falscher Schlüssel");
    assert!(go(Shop { versions: vec![&rustls::version::TLS12], ..shop(&far, &far) }).await.is_err(), "TLS 1.2");
    assert_eq!(go(Shop { versions: vec![&rustls::version::TLS12, &rustls::version::TLS13], ..shop(&far, &far) }).await, Ok(()));
    assert!(go(Shop { alpn: vec![], ..shop(&far, &far) }).await == Err(TunnelError::NoIdentity), "ohne ALPN");
    assert!(go(Shop { alpn: vec![b"http/1.1".to_vec()], ..shop(&far, &far) }).await.is_err(), "falsches ALPN");
    for first in [0u8, 2, 255] { assert_eq!(go(Shop { first: vec![first], ..shop(&far, &far) }).await, Err(TunnelError::Refused)); }
    // Zertifikate, die fast stimmen: Müll dahinter, davor, zu groß, ein Bit anders
    let cert = &far.cert;
    let mut near: Vec<Vec<u8>> = vec![[&cert[..], &[0]].concat(), cert[1..].to_vec(), cert[..cert.len() - 1].to_vec(), [&cert[..], &vec![0; 5000]].concat(), vec![], vec![0x30, 0x80]];
    for i in (0..cert.len()).step_by(3) { let mut c = cert.clone(); c[i] ^= 1; near.push(c); }
    let mut good = 0;
    for c in near {
        // Name, Laufzeit, Seriennummer und Unterschrift im Zertifikat zählen ausdrücklich nicht. Zählen muss der Schlüssel, und den beweist der Handschlag
        let same = spki_of(&c.clone().into()).is_some_and(|s| s == far.spki);
        let r = go(Shop { cert: c, ..shop(&far, &far) }).await;
        assert_eq!(r.is_ok(), same, "{r:?}");
        good += usize::from(same);
    }
    println!("{good} veränderte Zertifikate mit unverändertem Schlüssel angenommen, alle anderen abgelehnt");
    // Nie eine Wiederaufnahme, auch wenn der Server Karten verteilt und merkt
    let config = shop(&far, &far).config();
    for _ in 0..3 { assert_eq!(shake(config.clone(), vec![1], &me, far.id).await, (Ok(()), Some(rustls::HandshakeKind::Full))); }
}

/* ---------------------------------------------------------------- Eine Gegenstelle in fremder Hand */

type Answer = Arc<dyn Fn(String, SendResponse<Bytes>) -> Later<()> + Send + Sync>;
struct Desk(Arc<dyn Fn(DuplexStream) -> Later<()> + Send + Sync>);
impl Owner for Desk {
    fn dial(&self) -> Later<std::result::Result<Wire, DialError>> { let a = self.0.clone(); Box::pin(async move { let (near, far) = tokio::io::duplex(1 << 20); tokio::spawn(a(far)); Ok(Wire { io: Box::new(near), route: None }) }) }
    fn name(&self) -> String { "Fern".into() }
    fn change(&self) {}
    fn hello(&self, _name: &str, _version: &str, _system: Option<&str>) {}
    fn term(&self, _t: TermInfo) {}
    fn exit(&self, _e: TermExit) {}
    fn terms(&self, _all: Vec<TermInfo>) {}
    fn failed(&self, _e: DialError) {}
    fn forgotten(&self) {}
    fn unsent(&self, _lost: Vec<(String, String, u64)>, _why: Msg) {}
    fn wanted(&self) {}
    fn doubt(&self) {}
}
async fn serve(io: DuplexStream, answer: Answer) {
    let Ok(mut c) = h2::server::Builder::new().initial_window_size(1 << 20).initial_connection_window_size(1 << 24).handshake::<_, Bytes>(io).await else { return };
    while let Some(Ok((r, s))) = c.accept().await { tokio::spawn(answer(r.uri().path().to_owned(), s)); }
}
fn head(s: &mut SendResponse<Bytes>) -> std::result::Result<h2::SendStream<Bytes>, Torn> { Ok(s.send_response(Response::builder().status(200).body(()).unwrap(), false)?) }
const FIRST: &str = "{\"t\":\"stand\",\"x\":{\"projects\":{\"set\":[{\"id\":\"p\",\"name\":\"P\",\"root\":\"C:\\\\p\"}]}}}\n";
const NO_TERMS: &str = "{\"v\":[]}";
/// Eine Gegenstelle, die sich ordentlich vorstellt; `stand` und alles Übrige bestimmt der Angreifer
async fn evil(stand: impl Fn(h2::SendStream<Bytes>) -> Later<()> + Send + Sync + 'static, rest: impl Fn(String, SendResponse<Bytes>) -> Later<()> + Send + Sync + 'static) -> Arc<Peer> {
    let (stand, rest, typing, asked) = (Arc::new(stand), Arc::new(rest), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (t, a) = (typing.clone(), asked.clone());
    let answer: Answer = Arc::new(move |path, mut s| {
        let (stand, rest, typing, asked) = (stand.clone(), rest.clone(), t.clone(), a.clone());
        Box::pin(async move {
            match &*path {
                "/hallo" => { let mut tx = head(&mut s).unwrap(); let _ = push(&mut tx, json!({ "name": "Fern", "version": "1", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } }).to_string().into(), true).await; }
                "/stand" => { let mut tx = head(&mut s).unwrap(); let _ = push(&mut tx, FIRST.into(), false).await; stand(tx).await; }
                "/eingabe" => { let mut tx = head(&mut s).unwrap(); let _ = push(&mut tx, "{\"a\":0}\n".into(), false).await; typing.store(true, Relaxed); std::future::pending::<()>().await; }
                // Das fragt jede Leitung einmal von selbst
                "/ruf/terms" => { let mut tx = head(&mut s).unwrap(); let _ = push(&mut tx, NO_TERMS.into(), true).await; asked.store(true, Relaxed); }
                _ => rest(path, s).await,
            }
        })
    });
    let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(Arc::new(move |io| Box::pin(serve(io, answer.clone()))))), Default::default(), None, 0);
    peer.there(There::Yes);
    // Der Strom für Eingaben und die Frage nach den Terminals kommen als Letztes und erst, wenn sie schon als verbunden gilt. Wer Aufgaben zählt, zählte sie sonst nicht immer mit
    assert!(until(10_000, || peer.connected() && typing.load(Relaxed) && asked.load(Relaxed)).await);
    peer
}
fn calm(_tx: h2::SendStream<Bytes>) -> Later<()> { Box::pin(async move { let _keep = _tx; std::future::pending::<()>().await }) }

/// Ein Tunnel steht, bevor die andere Seite zugesagt hat. Der Text einer Absage kommt von der Werkbank drüben: Als Antwort der App darf er nie erscheinen
#[tokio::test(flavor = "multi_thread")]
async fn tunnel_vor_der_zusage() {
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    let g = go.clone();
    let peer = evil(calm, move |path, mut s| { let g = g.clone(); Box::pin(async move {
        g.acquire().await.unwrap().forget();
        let status = path.rsplit('/').next().unwrap().parse::<u16>().unwrap();
        let mut tx = s.send_response(Response::builder().status(status).body(()).unwrap(), false).unwrap();
        let _ = push(&mut tx, "HTTP/1.1 200 OK\r\n".into(), true).await;
    }) }).await;
    for (status, want) in [(200, Ok(17)), (204, Err(std::io::ErrorKind::ConnectionRefused)), (302, Err(std::io::ErrorKind::ConnectionRefused)), (403, Err(std::io::ErrorKind::ConnectionRefused)), (500, Err(std::io::ErrorKind::ConnectionRefused))] {
        let mut t = tokio::time::timeout(Duration::from_secs(10), peer.tcp(status)).await.expect("wartet auf die Zusage").unwrap();
        assert_eq!(std::future::poll_fn(|cx| t.poll_write(cx, b"GET / HTTP/1.1\r\n\r\n")).await.unwrap(), 18);
        let mut all = [0; 100];
        let mut buf = tokio::io::ReadBuf::new(&mut all);
        let early = std::future::poll_fn(|cx| std::task::Poll::Ready(t.poll_read(cx, &mut buf).is_pending())).await;
        assert!(early, "vor der Zusage gibt es nichts zu lesen");
        go.add_permits(1);
        let mut read = async || { let r = std::future::poll_fn(|cx| t.poll_read(cx, &mut buf)).await; r.map(|()| buf.filled().len()).map_err(|e| e.kind()) };
        assert_eq!(read().await, want, "{status}");
        assert_eq!(read().await, want, "{status}, noch einmal gelesen");
    }
    peer.close();
}

/// Was drüben ankam: Weg, Inhalt und womit es endete (`None` = ordentlich)
type Seen = Arc<Mutex<Vec<(String, usize, Option<Option<h2::Reason>>)>>>;
/// Eine Gegenstelle, die mitschreibt und nie antwortet, außer bei Dateien. Nach den Terminals fragt jede Leitung einmal von selbst, das zählt hier nicht; `gate` hält die Leitung zurück, bis jemand sie freigibt
fn witness(seen: Seen, gate: Arc<tokio::sync::Semaphore>) -> Arc<Peer> {
    Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(Arc::new(move |io| { let (seen, gate) = (seen.clone(), gate.clone()); Box::pin(async move {
        gate.acquire().await.unwrap().forget();
        let mut c = h2::server::handshake(io).await.unwrap();
        while let Some(Ok((r, mut s))) = c.accept().await {
            let (path, seen) = (r.uri().path().to_owned(), seen.clone());
            tokio::spawn(async move {
                if let Some(first) = match &*path { "/hallo" => Some(json!({ "name": "Fern", "version": "1", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } }).to_string()), "/stand" => Some(FIRST.into()), "/eingabe" => Some("{\"a\":0}\n".into()), "/ruf/terms" => Some(NO_TERMS.into()), _ => None } {
                    let mut tx = head(&mut s).unwrap();
                    let _ = push(&mut tx, first.into(), matches!(&*path, "/hallo" | "/ruf/terms")).await;
                    return std::future::pending().await;
                }
                let at = { let mut all = seen.lock().unwrap(); all.push((path.clone(), 0, None)); all.len() - 1 };
                let mut tx = path.starts_with("/datei").then(|| { let mut tx = s.send_response(Response::builder().header("content-length", 1000).body(()).unwrap(), false).unwrap(); tx.send_data("x".into(), false).unwrap(); tx });
                let mut body = r.into_body();
                while let Some(Ok(b)) = body.data().await { let _ = body.flow_control().release_capacity(b.len()); seen.lock().unwrap()[at].1 += b.len(); }
                let whole = body.is_end_stream();
                if whole { seen.lock().unwrap()[at].2 = Some(None); }
                let why = std::future::poll_fn(|cx| match &mut tx { Some(tx) => tx.poll_reset(cx), None => s.poll_reset(cx) }).await;
                if let Ok(why) = why { seen.lock().unwrap()[at].2 = Some(Some(why)); }
            });
        }
    }) }))), Default::default(), None, 0)
}
/// Während einer Unterbrechung wartet eine Anfrage auf die Leitung. Wer sie vorher aufgibt, will sie nicht mehr: Sie geht auch später nicht hinaus, sonst bestellt ein POST, den niemand mehr sieht
#[tokio::test(flavor = "multi_thread")]
async fn aufgegebenes_geht_nie_hinaus() {
    let (seen, gate) = (Seen::default(), Arc::new(tokio::sync::Semaphore::new(0)));
    let peer = witness(seen.clone(), gate.clone());
    peer.there(There::Yes);
    let (a, b, c, d) = (peer.clone(), peer.clone(), peer.clone(), peer.clone());
    let all = [
        tokio::spawn(async move { drop(a.tcp(3000).await); }), tokio::spawn(async move { drop(b.call("openSession", vec![]).await); }),
        tokio::spawn(async move { drop(c.upload("p", "n", 3, &b"abc"[..], |_| {}).await); }), tokio::spawn(async move { drop(d.file(FileKind::Asset, "a", None, None).await); }),
    ];
    wait(300).await;
    for t in &all { assert!(!t.is_finished(), "wartet auf die Leitung"); t.abort(); }
    gate.add_permits(1);
    assert!(until(10_000, || peer.connected()).await);
    // Was danach kommt, kommt an: Vor ihm wäre auch das Aufgegebene da gewesen
    let p = peer.clone();
    let t = tokio::spawn(async move { p.call("letzter", vec![json!("x")]).await });
    assert!(until(5000, || !seen.lock().unwrap().is_empty()).await);
    wait(200).await;
    assert_eq!(seen.lock().unwrap().iter().map(|x| &*x.0).collect::<Vec<_>>(), ["/ruf/letzter"]);
    // Ist ein Befehl schon unterwegs, kommt er ganz an, auch wenn die App gleich danach nicht mehr wartet: Halb geschickt wäre er still verloren
    t.abort();
    for i in 0..50 {
        let (p, n) = (peer.clone(), seen.lock().unwrap().len());
        let mut f = Box::pin(async move { p.call("schnell", vec![json!("y".repeat(200_000))]).await });
        std::future::poll_fn(|cx| { assert!(f.as_mut().poll(cx).is_pending()); std::task::Poll::Ready(()) }).await;
        drop(f);
        assert!(until(5000, || seen.lock().unwrap().get(n).is_some_and(|x| x.1 == 200_004 && x.2 == Some(None))).await, "{i}: {:?}", seen.lock().unwrap().last());
    }
    peer.close();
}
/// Im Schlaf stehen die Zeitgeber, die Uhr geht weiter. Was vor dem Einstecken des Handys wartete, darf nicht Stunden später doch noch geschehen
#[tokio::test]
async fn nach_dem_schlaf_gilt_nichts_mehr() {
    let (seen, gate) = (Seen::default(), Arc::new(tokio::sync::Semaphore::new(1)));
    let peer = witness(seen.clone(), gate.clone());
    peer.there(There::Yes);
    assert!(until(10_000, || peer.connected()).await);
    peer.pause(true);
    peer.pause(false);
    peer.there(There::Yes);
    let typed = peer.write("t", "alt");
    let (a, b) = (peer.clone(), peer.clone());
    let call = tokio::spawn(async move { a.call("endSession", vec![]).await.map(drop) });
    let up = tokio::spawn(async move { b.upload("p", "n", 3, &b"abc"[..], |_| {}).await.map(drop) });
    wait(200).await;
    assert!(!call.is_finished() && !up.is_finished(), "wartet auf die Leitung");
    SLEPT.set(3_600_000);
    gate.add_permits(1);
    assert!(until(10_000, || peer.connected()).await);
    let end = |r: Option<std::result::Result<(), crate::msg::Fail>>| r.unwrap_or_else(|| panic!("ging nach dem Schlaf noch hinaus: {:?}", seen.lock().unwrap())).unwrap_err().msg.key().to_owned();
    let soon = Duration::from_secs(3);
    assert_eq!(end(tokio::time::timeout(soon, call).await.ok().map(|r| r.unwrap())), "remote.errOffline");
    assert_eq!(end(tokio::time::timeout(soon, up).await.ok().map(|r| r.unwrap())), "remote.errOffline");
    assert_eq!(end(tokio::time::timeout(soon, typed).await.ok().map(|r| r.unwrap())), "remote.errLost");
    assert!(seen.lock().unwrap().is_empty(), "{:?}", seen.lock().unwrap());
    peer.close();
}
/// Wie eine Antwort danebengeht, während das Handy wählt oder ruft
#[derive(Debug, Clone, Copy, PartialEq)]
enum Broken { /** Kopf, und im selben Zug ist die Leitung weg */ Head, /** dazu ein halber Inhalt */ Half, /** ordentlich zu Ende, aber leer */ Empty, /** Kopf, dann nichts mehr; die Leitung lebt */ Silent, /** nicht einmal ein Kopf */ Mute }
/// Die erste Leitung antwortet auf `path` so, jede weitere richtig
fn breaking(path: &'static str, how: Broken, dials: Arc<AtomicUsize>) -> Arc<Peer> {
    Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(Arc::new(move |io| { let first = dials.fetch_add(1, Relaxed) == 0; Box::pin(async move {
        let mut c = h2::server::handshake(io).await.unwrap();
        let mut open = vec![];
        while let Some(Ok((r, mut s))) = c.accept().await {
            let p = r.uri().path().to_owned();
            if first && p == path && how == Broken::Mute { open.push((r, s, None)); continue; }
            if first && p == path {
                let mut tx = s.send_response(Response::new(()), how == Broken::Empty).unwrap();
                if how == Broken::Half { tx.send_data("{\"t".into(), false).unwrap(); }
                if matches!(how, Broken::Head | Broken::Half) { return std::future::poll_fn(|cx| { let _ = c.poll_closed(cx); std::task::Poll::Ready(()) }).await; }
                open.push((r, s, Some(tx)));
                continue;
            }
            let good = match &*p { "/hallo" => json!({ "name": "Fern", "version": "1", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } }).to_string(), "/stand" => FIRST.into(), _ => { open.push((r, s, None)); continue } };
            let mut tx = s.send_response(Response::new(()), false).unwrap();
            tx.send_data(good.into(), p == "/hallo").unwrap();
            open.push((r, s, Some(tx)));
        }
    }) }))), Default::default(), None, 0)
}
/// Was auch immer beim Wählen danebengeht: Der Versuch endet, und der nächste kommt. Ein Ruf endet ebenso
#[tokio::test(start_paused = true)]
async fn kein_versuch_haengt() {
    for path in ["/hallo", "/stand", "/ruf/x"] { for how in [Broken::Head, Broken::Half, Broken::Empty, Broken::Silent, Broken::Mute] {
        let (dials, since) = (Arc::<AtomicUsize>::default(), tokio::time::Instant::now());
        let peer = breaking(path, how, dials.clone());
        peer.there(There::Yes);
        let soon = async { while !peer.connected() { wait(20).await; } };
        assert!(tokio::time::timeout(Duration::from_secs(90), soon).await.is_ok(), "{path} {how:?}: hängt nach {} Anwahlen", dials.load(Relaxed));
        if path == "/ruf/x" { assert!(tokio::time::timeout(Duration::from_secs(200), peer.call("x", vec![])).await.expect("der Ruf hängt").is_err(), "{how:?}"); }
        println!("{path} {how:?}: {:?}, {} Anwahlen", since.elapsed(), dials.load(Relaxed));
        peer.close();
    } }
}
/// Der erste Stand kommt über ein schwaches Netz stetig, aber 60 s lang: Das ist kein Hänger, sonst finge jeder Versuch von vorn an und das Handy käme nie hinein
#[tokio::test(start_paused = true)]
async fn langsamer_erster_stand_kommt_an() {
    let dials = Arc::<AtomicUsize>::default();
    let n = dials.clone();
    let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(Arc::new(move |io| { n.fetch_add(1, Relaxed); Box::pin(serve(io, Arc::new(|path, mut s| Box::pin(async move {
        let mut tx = head(&mut s).unwrap();
        if path == "/hallo" { return drop(push(&mut tx, json!({ "name": "Fern", "version": "1", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } }).to_string().into(), true).await); }
        if path != "/stand" { return std::future::pending().await; }
        for part in FIRST.as_bytes().chunks(FIRST.len().div_ceil(4)) { wait(20_000).await; let _ = push(&mut tx, Bytes::from_static(part), false).await; }
        std::future::pending().await
    })))) }))), Default::default(), None, 0);
    peer.there(There::Yes);
    let since = tokio::time::Instant::now();
    assert!(tokio::time::timeout(Duration::from_secs(300), async { while !peer.connected() { wait(50).await; } }).await.is_ok(), "nie verbunden, {} Anwahlen", dials.load(Relaxed));
    let took = since.elapsed();
    assert!(dials.load(Relaxed) == 1 && took > Duration::from_secs(60), "{} Anwahlen, {took:?}", dials.load(Relaxed));
    // Danach ist Stille normal
    wait(200_000).await;
    assert!(peer.connected() && dials.load(Relaxed) == 1, "{} Anwahlen", dials.load(Relaxed));
    peer.close();
}
/// Abgebrochenes endet drüben mit CANCEL. Bei NO_ERROR hält Node 22 den Strom offen, solange dort noch Antwort wartet, und nach 200 davon ist die Werkbank dauerhaft „beschäftigt“
#[tokio::test(flavor = "multi_thread")]
async fn abgebrochenes_endet_mit_cancel() {
    let (seen, gate) = (Seen::default(), Arc::new(tokio::sync::Semaphore::new(1)));
    let peer = witness(seen.clone(), gate);
    peer.there(There::Yes);
    assert!(until(10_000, || peer.connected()).await);
    let write = async |shut: bool| {
        let mut t = peer.tcp(3000).await.unwrap();
        assert_eq!(std::future::poll_fn(|cx| t.poll_write(cx, b"POST / HTTP/1.1\r\n\r\n")).await.unwrap(), 19);
        if shut { t.shutdown().unwrap(); }
        wait(50).await;
        t
    };
    drop(write(false).await); // vor der Zusage
    drop(write(true).await); // hier ist schon alles gesagt, nur die Antwort fehlt noch
    let up = tokio::time::timeout(Duration::from_millis(100), peer.upload("p", "n", 1 << 40, tokio::io::repeat(1), |_| {})).await;
    assert!(up.is_err(), "mitten im Hochladen");
    let mut d = peer.file(FileKind::Asset, "a", None, None).await.unwrap();
    assert_eq!(d.body.chunk().await.unwrap().unwrap(), "x");
    drop(d);
    assert!(until(5000, || { let s = seen.lock().unwrap(); s.len() == 4 && s.iter().all(|x| matches!(x.2, Some(Some(_)))) }).await, "{:?}", seen.lock().unwrap());
    for (path, _, end) in seen.lock().unwrap().iter() { assert_eq!(*end, Some(Some(h2::Reason::CANCEL)), "{path}"); }
    peer.close();
}

/// Zeilen, die gültiges JSON und sonst nichts sind, kosten die Gegenstelle nichts: Die Bremse (5000, dann 500 je Sekunde) wird vorher übersprungen. In TypeScript zahlt jede Zeile.
#[tokio::test(flavor = "multi_thread")]
async fn nutzlose_zeilen_im_stand_sind_umsonst() {
    // Die Flut beginnt erst, wenn die Verbindung gesehen ist, und endet mit dem Riss. Eine Uhr entscheidet nichts: Ohne Bremse kämen alle Zeilen an
    const ALL: u64 = 20_000_000;
    let run = async |line: &'static str| {
        let (sent, torn, go) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (n, t, g, block) = (sent.clone(), torn.clone(), go.clone(), Bytes::from(line.repeat(4000)));
        let peer = evil(move |mut tx| { let (n, t, g, block) = (n.clone(), t.clone(), g.clone(), block.clone()); Box::pin(async move {
            while !g.load(Relaxed) { wait(2).await; }
            while n.load(Relaxed) < ALL { if push(&mut tx, block.clone(), false).await.is_err() { return t.store(true, Relaxed); } n.fetch_add(4000, Relaxed); }
            std::future::pending::<()>().await;
        }) }, |_, _| Box::pin(async {})).await;
        go.store(true, Relaxed);
        until(60_000, || torn.load(Relaxed) || sent.load(Relaxed) >= ALL).await;
        peer.close();
        println!("{}: {} Zeilen, gerissen: {}", line.trim(), sent.load(Relaxed), torn.load(Relaxed));
        torn.load(Relaxed)
    };
    assert!(run("{\"t\":\"x\"}\n").await, "die Bremse greift");
    assert!(run("0\n").await, "auch Zeilen, mit denen niemand etwas anfängt, haben gekostet");
}

/// Kurz weg und sofort wieder da, auf einem Faden: Die Anmeldung merkt vom Anhalten nichts, bevor es weitergeht. Trotzdem legt sie auf und fragt neu, wer da ist, sonst bliebe das unbekannt
#[tokio::test]
async fn angehalten_und_sofort_weiter() {
    let id = someone();
    let proxy = Evil::start(Arc::new(move |v, tx| match v["t"].as_str().unwrap() {
        "erlaubt" => { let _ = tx.send(json!({ "t": "da", "ids": [id.to_string()] })); }
        "waehlen" => { let _ = tx.send(json!({ "t": "fehler", "n": v["n"], "code": "abgelehnt" })); }
        _ => {}
    })).await;
    let hub = phone(&folder("kurzweg"), json!([{ "id": id.to_string(), "proxy": proxy.url }]), json!({}));
    assert!(until(5000, || proxy.count("waehlen") > 0).await);
    for i in 1..=5 {
        let (visits, lists) = (proxy.visits.load(Relaxed), proxy.count("erlaubt"));
        hub.pause();
        hub.resume();
        assert!(until(5000, || proxy.visits.load(Relaxed) > visits && proxy.count("erlaubt") > lists).await, "{i}. Mal: keine neue Anmeldung");
    }
    // Ohne Pause dazwischen bleibt die Verbindung, wie sie ist
    let visits = proxy.visits.load(Relaxed);
    hub.resume();
    wait(500).await;
    assert_eq!(proxy.visits.load(Relaxed), visits);
    hub.close();
}

/// Nach dem Start und nach jeder Rückkehr gilt erst als geklärt, was der Proxy neu gesagt hat, und gewählt wird, sobald er „da“ sagt
#[tokio::test(flavor = "multi_thread")]
async fn nach_der_rueckkehr_zaehlt_nur_neues() {
    let (here, go, asked) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None::<Instant>)));
    let (id, fastest) = (someone(), Arc::new(Mutex::new(Duration::MAX)));
    let (h, g, a, f) = (here.clone(), go.clone(), asked.clone(), fastest.clone());
    let proxy = Evil::start(Arc::new(move |v, tx| match v["t"].as_str().unwrap() {
        "erlaubt" => {
            let (h, g, a, tx) = (h.clone(), g.clone(), a.clone(), tx.clone());
            tokio::spawn(async move {
                while !g.load(Relaxed) { wait(2).await; }
                *a.lock().unwrap() = Some(Instant::now());
                let _ = tx.send(json!({ "t": "da", "ids": if h.load(Relaxed) { vec![id.to_string()] } else { vec![] } }));
            });
        }
        "waehlen" => {
            if let Some(t) = a.lock().unwrap().take() { let mut f = f.lock().unwrap(); *f = f.min(t.elapsed()); }
            let _ = tx.send(json!({ "t": "fehler", "n": v["n"], "code": "offline" }));
        }
        _ => {}
    })).await;
    let peers = json!([{ "id": id.to_string(), "proxy": proxy.url }]);
    let hub = phone(&folder("rueckkehr"), peers.clone(), json!({}));
    assert!(!hub.settled(), "gleich nach dem Start");
    assert!(until(5000, || proxy.count("erlaubt") > 0).await);
    wait(100).await;
    assert!(!hub.settled(), "angemeldet, aber noch nichts gehört");
    go.store(true, Relaxed);
    assert!(until(5000, || hub.settled()).await, "sie ist nicht da");
    here.store(true, Relaxed);
    for _ in 0..6 {
        go.store(false, Relaxed);
        hub.pause();
        let (visits, dials) = (proxy.visits.load(Relaxed), proxy.count("waehlen"));
        hub.resume();
        assert!(!hub.settled(), "was vorher galt, zählt nicht");
        assert!(until(5000, || proxy.visits.load(Relaxed) > visits).await);
        wait(50).await;
        assert!(!hub.settled());
        go.store(true, Relaxed);
        assert!(until(5000, || proxy.count("waehlen") > dials && hub.settled()).await, "„da“, gewählt, und doch nicht erreicht");
        wait(50).await;
    }
    hub.close();
    let fastest = *fastest.lock().unwrap();
    println!("nach „da“ gewählt in {fastest:?}");
    assert!(fastest < Duration::from_millis(150), "der Versuch vor der Anmeldung hat einen Abstand ausgelöst: {fastest:?}");
    // Kein Proxy zu erreichen: Das sagt nichts über sie
    let hub = phone(&folder("rueckkehr2"), json!([{ "id": id.to_string(), "proxy": "http://127.0.0.1:9" }]), json!({}));
    wait(1500).await;
    assert!(!hub.settled());
    hub.close();
}

/// Hält das Terminal in der App an, nimmt der Kern weiter an: 64 Stücke zu je bis zu 20 MB
struct Stuck(Arc<AtomicBool>);
impl TermSink for Stuck {
    fn reset(&self) {}
    fn data(&self, _t: &str) { while !self.0.load(Relaxed) { std::thread::sleep(Duration::from_millis(20)); } }
    fn size(&self, _c: u16, _r: u16, _mine: bool, _by: &str) {}
    fn resumed(&self) {}
    fn caught_up(&self) {}
    fn ended(&self, _code: i64) {}
}
/// Schreibt mit, was die Anzeige gesagt bekommt: „<“ = Neuanfang, „>“ = es geht weiter, „|“ = ab hier läuft es
#[derive(Default)]
struct Tape(Mutex<String>);
impl Tape { fn all(&self) -> String { self.0.lock().unwrap().clone() } fn add(&self, t: &str) { self.0.lock().unwrap().push_str(t); } }
impl TermSink for Tape {
    fn reset(&self) { self.add("<"); }
    fn data(&self, t: &str) { self.add(t); }
    fn size(&self, _c: u16, _r: u16, _mine: bool, _by: &str) { self.add("#"); }
    fn resumed(&self) { self.add(">"); }
    fn caught_up(&self) { self.add("|"); }
    fn ended(&self, _code: i64) { self.add("."); }
}
/// Das Ende des Verlaufs steht genau an seiner Stelle, auch mitten in einem Stück, zwischen zwei Hälften, nach einem Abriss und nach einem Neuanfang. Ohne Angabe oder mit einer erlogenen
/// wartet die Anzeige nicht ewig.
#[tokio::test(flavor = "multi_thread")]
async fn ende_des_verlaufs() {
    // Je Terminal die Verbindungen der Reihe nach: Zeilen und Pausen in ms. „x“ reißt ab, sonst bleibt die Leitung stehen
    type Part = (&'static str, u64);
    let scripts: Arc<HashMap<&str, Vec<Vec<Part>>>> = Arc::new(HashMap::from([
        ("genau", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":4}"#, 0), (r#"{"s":[80,24]}"#, 0), (r#"{"d":"abcde"}"#, 0), (r#"{"d":"f"}"#, 0)]]),
        ("leer", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":0}"#, 100), (r#"{"d":"a"}"#, 0)]]),
        ("haelfte", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":2}"#, 0), (r#"{"d":"a\ud83d"}"#, 100), (r#"{"d":"\ude42b"}"#, 0)]]),
        ("zeichen", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":2}"#, 0), (r#"{"d":"a🙂b"}"#, 0)]]),
        ("abriss", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":4}"#, 0), (r#"{"d":"ab"}"#, 0), ("x", 0)], vec![(r#"{"w":"a"}"#, 0), (r#"{"v":5}"#, 0), (r#"{"d":"cde"}"#, 0), (r#"{"d":"f"}"#, 0), ("x", 0)], vec![(r#"{"w":"a"}"#, 0), (r#"{"v":6}"#, 0), (r#"{"d":"g"}"#, 0)]]),
        ("neuanfang", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":9}"#, 0), (r#"{"d":"ab"}"#, 0), (r#"{"n":"b"}"#, 0), (r#"{"v":1}"#, 0), (r#"{"d":"cd"}"#, 0), (r#"{"n":"c"}"#, 0), (r#"{"v":1}"#, 0), (r#"{"d":"e"}"#, 0)]]),
        ("zu ende", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":9}"#, 0), (r#"{"d":"ab"}"#, 0), (r#"{"e":0}"#, 0)]]),
        ("alt", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"d":"ab"}"#, 100), (r#"{"d":"c"}"#, 900), (r#"{"d":"d"}"#, 0)]]),
        ("alt und laut", vec![[vec![(r#"{"n":"a"}"#, 0)], vec![(r#"{"d":"a"}"#, 100); 40]].concat()]),
        ("erlogen", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":9007199254740991}"#, 0), (r#"{"d":"ab"}"#, 6000), (r#"{"d":"c"}"#, 0)]]),
        ("zweimal", vec![vec![(r#"{"n":"a"}"#, 0), (r#"{"v":1}"#, 0), (r#"{"d":"ab"}"#, 0), (r#"{"v":3}"#, 0), (r#"{"d":"cd"}"#, 0)]]),
    ]));
    let (s, visits) = (scripts.clone(), Arc::new(Mutex::new(HashMap::<String, usize>::new())));
    let peer = evil(calm, move |path, mut r| { let (s, visits) = (s.clone(), visits.clone()); Box::pin(async move {
        let name = path.trim_start_matches("/terminal/").replace("%20", " ");
        let n = { let mut v = visits.lock().unwrap(); let n = v.entry(name.clone()).or_default(); *n += 1; *n - 1 };
        let mut tx = head(&mut r).unwrap();
        for (line, pause) in &s[&*name][n] {
            if *line == "x" { wait(100).await; return tx.send_reset(h2::Reason::CANCEL); }
            let _ = push(&mut tx, format!("{line}\n").into(), false).await;
            wait(*pause).await;
        }
        std::future::pending::<()>().await;
    }) }).await;
    let tapes: Vec<_> = scripts.keys().map(|k| { let t = Arc::new(Tape::default()); (*k, t.clone(), peer.attach(k, t, false)) }).collect();
    let want: HashMap<&str, &str> = HashMap::from([
        ("genau", "<#abc|def"), ("leer", "<|a"), ("haelfte", "<a|🙂b"), ("zeichen", "<a🙂|b"), ("abriss", "<ab>cde|f>|g"), ("neuanfang", "<ab<c|d<e|"), ("zu ende", "<ab."), ("alt", "<abc|d"), ("erlogen", "<ab|c"), ("zweimal", "<a|bcd"),
    ]);
    for (k, t, _) in &tapes {
        if let Some(w) = want.get(k) { until(20_000, || t.all() == *w).await; assert_eq!(t.all(), *w, "{k}"); }
        else { // Wo genau, hängt an der Uhr
            let done = || t.all().replace('|', "").len() == 41;
            assert!(until(20_000, done).await, "{}", t.all());
            assert_eq!(t.all().matches('|').count(), 1, "{}", t.all());
        }
    }
    wait(500).await;
    for (k, t, stop) in tapes { if let Some(w) = want.get(k) { assert_eq!(t.all(), *w, "{k}, später"); } stop.cancel(); }
    peer.close();
}

/// Wer nicht mehr hinsieht, wird gleich losgelassen und nicht erst nach der Minute, in der man noch weitermachen könnte
#[tokio::test(start_paused = true)]
async fn eine_abgehaengte_anzeige_wird_losgelassen() {
    let peer = evil(calm, |_, mut r| Box::pin(async move { let Ok(mut tx) = head(&mut r) else { return }; let _ = push(&mut tx, "{\"n\":\"a\"}\n{\"v\":1}\n{\"d\":\"a\"}\n".into(), false).await; let _ = std::future::poll_fn(|cx| tx.poll_reset(cx)).await; })).await;
    let tasks = || tokio::runtime::Handle::current().metrics().num_alive_tasks();
    let idle = tasks();
    let mut last = std::sync::Weak::<Tape>::new();
    for i in 0..50 {
        let t = Arc::new(Tape::default());
        let stop = peer.attach("t", t.clone(), i > 0);
        if i % 5 == 0 { assert!(until(10_000, || t.all().ends_with('|')).await, "{}", t.all()); }
        assert!(until(5000, || last.strong_count() == 0).await, "die vorige Anzeige lebt noch");
        last = Arc::downgrade(&t);
        stop.cancel();
    }
    assert!(until(5000, || last.strong_count() == 0).await);
    assert!(until(5000, || tasks() == idle + 1).await, "gemerkt wird nur die Stelle des letzten: {} Aufgaben statt {idle}", tasks());
    // Und auch die nur so lange, wie dort noch jemand weitermachen könnte. Danach ist alles wie vor dem ersten Hinsehen
    wait(50_000).await;
    assert_eq!(tasks(), idle + 1);
    wait(15_000).await;
    assert_eq!(tasks(), idle, "liegen geblieben");
    peer.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_staut_im_speicher() {
    if !alone("terminal_staut_im_speicher") { return; }
    const LINE: usize = 8_000_000;
    let sent = Arc::new(AtomicU64::new(0));
    let (n, block) = (sent.clone(), Bytes::from(format!("{{\"d\":\"{}\"}}\n", "x".repeat(LINE))));
    let peer = evil(calm, move |path, mut s| {
        let (n, block) = (n.clone(), block.clone());
        Box::pin(async move {
            if !path.starts_with("/terminal/") { return; }
            let mut tx = head(&mut s).unwrap();
            let _ = push(&mut tx, "{\"n\":\"a\"}\n".into(), false).await;
            while push(&mut tx, block.clone(), false).await.is_ok() { n.fetch_add(1, Relaxed); }
        })
    }).await;
    let done = Arc::new(AtomicBool::new(false));
    let ((), grown) = peak(async {
        let stop = peer.attach("t", Arc::new(Stuck(done.clone())), false);
        let (mut last, mut quiet) = (0, 0);
        while quiet < 40 { wait(50).await; let now = sent.load(Relaxed); if now == last { quiet += 1; } else { (last, quiet) = (now, 0); } }
        stop.cancel();
    }).await;
    done.store(true, Relaxed);
    peer.close();
    let took = sent.load(Relaxed);
    println!("Anzeige steht: {took} Stücke zu {} MB abgenommen, Speicher +{grown} MB; erlaubt sind 20 MB je Stück, also bis {} MB", LINE / 1_000_000, 65 * 20);
    assert!(took * (LINE as u64) < 64_000_000, "{} MB angenommen, ohne dass jemand etwas anzeigt", took * LINE as u64 / 1_000_000);
}

/// Ein Objekt sieht nach wenig aus, belegt gelesen aber ein Vielfaches seines Texts, vor allem ineinander gesteckt
fn nested() -> (String, usize) {
    const DEEP: usize = 100;
    let one = "{\"a\":".repeat(DEEP) + "0" + &"}".repeat(DEEP);
    let n = 1_950_000 / (DEEP + 1);
    (format!("[{}]", vec![one; n].join(",")), n * DEEP)
}
#[tokio::test(flavor = "multi_thread")]
async fn kleine_antwort_grosser_speicher() {
    if !alone("kleine_antwort_grosser_speicher") { return; }
    let (list, n) = nested();
    let body = Bytes::from(format!("{{\"v\":{list}}}"));

    let size = body.len() as u64 / 1_000_000;
    let peer = evil(calm, move |_, mut s| { let body = body.clone(); Box::pin(async move { let mut tx = head(&mut s).unwrap(); let _ = push(&mut tx, body, true).await; }) }).await;
    wait(300).await;
    let (r, grown) = peak(peer.call("history", vec![])).await;
    let ok = r.is_ok();
    drop(r);
    peer.close();
    println!("{size} MB Antwort aus {n} Objekten: angenommen {ok}, Speicher +{grown} MB");
    assert!(grown < 200, "aus {size} MB werden {grown} MB");
}
/// Dasselbe über den Dauerstrom, ohne dass jemand etwas aufruft: ein einziger Eintrag, der ganz gelesen wird, bevor sich zeigt, dass er nichts taugt
#[tokio::test(flavor = "multi_thread")]
async fn kleiner_stand_grosser_speicher() {
    if !alone("kleiner_stand_grosser_speicher") { return; }
    let (list, n) = nested();
    let go = Arc::new(AtomicBool::new(false));
    let (g, line) = (go.clone(), Bytes::from(format!("{{\"t\":\"stand\",\"x\":{{\"sessions\":{{\"set\":[{list}]}}}}}}\n")));
    let size = line.len() as u64 / 1_000_000;
    let left = Arc::new(AtomicBool::new(false));
    let l = left.clone();
    let peer = evil(move |mut tx| { let (g, line, l) = (g.clone(), line.clone(), l.clone()); Box::pin(async move { while !g.load(Relaxed) { wait(5).await; } let _ = push(&mut tx, line, false).await; l.store(true, Relaxed); std::future::pending::<()>().await; }) }, |_, _| Box::pin(async {})).await;
    wait(300).await;
    let (_, grown) = peak(async { go.store(true, Relaxed); until(20_000, || left.load(Relaxed)).await; wait(4000).await; }).await;
    let up = peer.connected();
    peer.close();
    println!("{size} MB in einer Zeile des Stands aus {n} Objekten: Speicher +{grown} MB, Leitung steht noch: {up}");
    assert!(grown < 200, "aus {size} MB werden {grown} MB");
}

/// Alles, was `wire::weight` gerade noch durchlässt, in jeder Form: als Antwort und als Eintrag im Stand. Nichts davon darf das Handy den Speicher kosten
#[tokio::test(flavor = "multi_thread")]
async fn keine_erlaubte_nachricht_braucht_viel_speicher() {
    const NAME: &str = "keine_erlaubte_nachricht_braucht_viel_speicher";
    let deep = |a: &str, b: &str| a.repeat(100) + "0" + &b.repeat(100);
    let keys = |n: usize| format!("{{{}}}", (0..n).map(|i| format!("\"k{i}\":0")).collect::<Vec<_>>().join(","));
    // Name, ein Stück, das sich wiederholt. Bei „@“ sind es Schlüssel eines einzigen Objekts
    let forms: Vec<(&str, String)> = vec![
        ("0", "0".into()), ("1.5e300", "1.5e300".into()), ("\"\"", "\"\"".into()), ("\"a\"", "\"a\"".into()), ("kurzer Text", "\"abcdefghijklmnopq\"".into()), ("{}", "{}".into()), ("[]", "[]".into()), ("[0]", "[0]".into()), ("[[0]]", "[[0]]".into()),
        ("{\"a\":0}", "{\"a\":0}".into()), ("{\"\":[0]}", "{\"\":[0]}".into()), ("4 Schlüssel", keys(4)), ("12 Schlüssel", keys(12)), ("40 Schlüssel", keys(40)), ("Objekte 100 tief", deep("{\"a\":", "}")), ("Listen 100 tief", deep("[", "]")),
        ("@Schlüssel", String::new()), ("langer Text", format!("\"{}\"", "x".repeat(60_000_000))), ("Text aus Zeilenenden", format!("\"{}\"", "\\n".repeat(30_000_000))),
    ];
    let Some(at) = std::env::var("WB_FORM").ok().and_then(|n| n.parse::<usize>().ok()) else {
        // Jede Form in einem eigenen Prozess, sechs zugleich
        let (next, worst) = (AtomicUsize::new(0), AtomicU64::new(0));
        std::thread::scope(|s| for _ in 0..6 { s.spawn(|| loop {
            let at = next.fetch_add(1, Relaxed);
            if at >= forms.len() * 3 { return; }
            let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &format!("angriff::{NAME}"), "--nocapture"]).env("WB_FORM", at.to_string()).output().unwrap();
            let said = String::from_utf8_lossy(&o.stdout).into_owned();
            assert!(o.status.success(), "{said}{}", String::from_utf8_lossy(&o.stderr));
            let line = said.lines().find(|l| l.contains("Speicher +")).unwrap_or_default().to_owned();
            worst.fetch_max(line.rsplit('+').next().and_then(|n| n.split(' ').next()).and_then(|n| n.parse::<u64>().ok()).expect("gemessen"), Relaxed);
            println!("{line}");
        }); });
        let worst = worst.into_inner();
        println!("höchster Zuwachs: {worst} MB");
        assert!(worst < 220, "{worst} MB");
        return;
    };
    let ((name, one), way) = (&forms[at / 3], at % 3);
    let one = &if one.is_empty() { keys(5000) } else { one.clone() };
    let max = [crate::wire::MAX_VALUE, MAX_STAND, MAX_STAND][way] - 5000;
    let (each, long) = (crate::wire::weight(format!("{one},").as_bytes()), 60_000_000);
    let list = if *name == "@Schlüssel" { format!("{{{}}}", (0..(max / 110).min(long / 12)).map(|i| format!("\"{i:x}\":0")).collect::<Vec<_>>().join(",")) } else { format!("[{}]", vec![one.as_str(); (max / each).min(long / one.len()).max(1)].join(",")) };
    let body = Bytes::from(match way {
        0 => format!("{{\"v\":{list}}}"),
        1 => format!("{{\"t\":\"stand\",\"x\":{{\"sessions\":{{\"set\":{list}}}}}}}\n"),
        // Dieselben Stücke als Bilder von Meetings: Aus jedem wird, was immer darin steht, ein ganzer Eintrag
        _ => { let shots = vec![one.as_str(); 5000.min(1_000_000 / one.len()).max(1)].join(","); let m = |i: usize| format!("{{\"id\":\"m{i}\",\"projectId\":\"p\",\"name\":\"n\",\"shots\":[{shots}]}}"); let each = crate::wire::weight(m(0).as_bytes()) + 70;
               format!("{{\"t\":\"stand\",\"x\":{{\"meetings\":{{\"set\":[{}]}}}}}}\n", (0..(max / each).min(long / m(0).len()).clamp(1, 3000)).map(m).collect::<Vec<_>>().join(",")) }
    });
    drop(list);
    assert!(crate::wire::weight(&body) <= max + 5000);
    let (size, go, left) = (body.len(), Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (g, l, line, reply) = (go.clone(), left.clone(), if way == 0 { Bytes::new() } else { body.clone() }, body);
    let peer = evil(move |mut tx| { let (g, l, line) = (g.clone(), l.clone(), line.clone()); Box::pin(async move { while !g.load(Relaxed) { wait(5).await; } let _ = push(&mut tx, line, false).await; l.store(true, Relaxed); std::future::pending::<()>().await; }) },
        move |_, mut s| { let reply = reply.clone(); Box::pin(async move { let mut tx = head(&mut s).unwrap(); let _ = push(&mut tx, reply, true).await; }) }).await;
    wait(300).await;
    let (ok, grown) = peak(async {
        if way == 0 { return peer.call("x", vec![]).await.is_ok(); }
        go.store(true, Relaxed);
        until(30_000, || left.load(Relaxed)).await;
        wait(3000).await;
        peer.connected()
    }).await;
    println!("{:<22} {:<8} {:>5.1} MB, angenommen: {ok}, Speicher +{grown} MB", name, ["Antwort", "Einträge", "Bilder"][way], size as f64 / 1e6);
    peer.close();
}

/// Ein Stand, in dem alles neu ist, darf nicht mit der Zahl der Einträge im Quadrat kosten
#[test]
fn stand_kostet_im_quadrat() {
    let raw = |n: usize, at: u32| { let l: Vec<Value> = (0..n).map(|i| json!({ "id": format!("a{i}"), "projectId": "p", "name": "x.txt", "path": "", "kind": "text", "by": "du", "at": at, "size": 1 })).collect(); json!({ "assets": { "set": l } }).to_string() };
    let cost = |n: usize| {
        let (a, b) = (raw(n, 1), raw(n, 2));
        let mut ix = 1.0;
        let s = apply(&State::default(), &mut ix, &a);
        assert_eq!(s.assets.len(), n);
        let t = Instant::now();
        let fresh = apply(&State::default(), &mut ix, &b);
        let first = t.elapsed();
        let t = Instant::now();
        let s = apply(&s, &mut ix, &b);
        assert_eq!((s.assets.len(), s.assets[n - 1].at, fresh.assets.len()), (n, 2, n));
        (first, t.elapsed(), b.len())
    };
    let _ = cost(1000);
    // Der beste von drei Versuchen: Einen einzelnen bremst auf einem vollen Rechner auch etwas anderes
    let best = |n: usize| (0..3).map(|_| cost(n)).min_by_key(|x| x.1).unwrap();
    let ((_, small, _), (first, large, size)) = (best(5000), best(20_000));
    println!("5000 geänderte Assets: {small:?}, 20.000 ({:.1} MB): {large:?}; dieselben 20.000 ganz neu: {first:?}", size as f64 / 1e6);
    assert!(large < small * 8, "viermal so viel kostet {:.0}-mal so viel", large.as_secs_f64() / small.as_secs_f64());
}

/// Tief verschachteltes JSON darf den Stapel nicht sprengen, egal auf welchem Weg es kommt
#[test]
fn tiefes_json_stuerzt_nicht_ab() {
    let run = std::thread::Builder::new().stack_size(512 * 1024).spawn(|| for open in ["[", "{\"a\":", "[{\"set\":"] {
        for deep in [127, 129, 100_000] {
            let t = open.repeat(deep);
            let mut ix = 1.0;
            for t in [t.clone(), format!("{{\"assets\":{t}"), format!("{{\"assets\":{{\"set\":[{t}]}}}}"), format!("{{\"t\":{t}")] { let _ = (apply(&State::default(), &mut ix, &t), proto::read(&t), serde_json::from_str::<Value>(&t).is_ok(), serde_json::from_str::<&serde_json::value::RawValue>(&t).is_ok()); }
        }
    }).unwrap();
    run.join().unwrap();
}

/* ---------------------------------------------------------------- Ablage */

/// Kaputtes, Fremdes und Zurückgedrehtes in der Ablage. Der Zufallswert je Datei wiederholt sich nicht
#[test]
fn ablage_unter_beschuss() {
    let dir = folder("ablage");
    let s = Store::new(&dir, &[9; 32]).unwrap();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..300 { s.write("a", b"gleich").unwrap(); let f = std::fs::read(dir.join("a")).unwrap(); assert!(seen.insert(f[4..16].to_vec()), "Nonce doppelt"); }
    // Unter Unix liest sonst niemand mit
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(dir.join("a")).unwrap().permissions().mode() & 0o777, 0o600); }
    // Der Stand einer Gegenstelle unter dem Namen einer anderen
    std::fs::copy(dir.join("a"), dir.join("b")).unwrap();
    assert_eq!(s.read("b").unwrap(), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Meldungen und Debug-Ausgaben: weder Geheimnis noch ganze Kennung
#[test]
fn debug_verraet_kein_geheimnis() {
    let (secret, id) = (random::<32>(), someone());
    let link = format!("https://p.example/koppeln#{}~{}", b64(&[&[1][..], &[5; 16], &secret, id.bytes()].concat()), b64(&[&[15][..], &sha256(b"Werkstatt-7319!")[..4], b"Werkstatt-7319!"].concat()));
    let i = read_link(&link, None).unwrap();
    assert_eq!((i.code.as_str(), i.secret), ("Werkstatt-7319!", secret));
    let me = Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap();
    for t in [format!("{:?}", i.peer), format!("{:?}", me.id), format!("{:?}", read_link(&format!("{link}x"), None).err()), format!("{:?}", proto::read(&json!({ "t": "anwesend", "id": id.to_string(), "da": true }).to_string()))] {
        assert!(!t.contains(&id.to_string()) && !t.contains(&me.id.to_string()) && !t.contains("Werkstatt") && !t.contains(&b64(&secret)), "{t}");
    }
}

/* ---------------------------------------------------------------- Würfeln */

/// Gewürfelte Eingaben, zu denen `pruefung/angriff/vergleich.mjs` die Antwort aus TypeScript kennt. Ohne WB_VERGLEICH (Pfad der Fälle) gibt es nichts zu tun.
/// Zählt je Art die Abweichungen und zeigt die ersten paar
#[test]
fn vergleich_mit_typescript() {
    use std::io::BufRead;
    let Some(path) = std::env::var_os("WB_VERGLEICH") else { return println!("WB_VERGLEICH fehlt, nichts verglichen") };
    let (mut me, mut n, mut off) = (None, std::collections::BTreeMap::<String, usize>::new(), std::collections::BTreeMap::<String, Vec<String>>::new());
    for line in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines() {
        let c: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let (kind, text) = (c["k"].as_str().unwrap(), c["v"].as_str().unwrap_or_default());
        let mut differ = |what: &str, ours: String, theirs: String| if ours != theirs { off.entry(what.into()).or_default().push(format!("{:?}\n      hier {ours:.300}\n      TS   {theirs:.300}", c.get("raw").and_then(Value::as_str).unwrap_or(text).chars().take(600).collect::<String>())); };
        *n.entry(kind.into()).or_default() += 1;
        match kind {
            "me" => me = DeviceId::parse(text),
            "link" => {
                let got = match read_link(text, me.as_ref()) {
                    Ok(i) => json!({ "ok": { "proxy": i.proxy.origin(), "invite": i.invite, "secret": i.secret.iter().map(|b| format!("{b:02x}")).collect::<String>(), "peer": i.peer.to_string(), "code": i.code } }),
                    Err(e) => json!({ "e": match e { PairError::Broken => "kaputt", PairError::TooNew => "zuNeu", PairError::Own => "eigene", _ => "?" } }),
                };
                differ("link", got.to_string(), c["r"].to_string());
            }
            "name" => {
                differ("cleanName", json!(clean_name(text)).to_string(), c["clean"].to_string());
                differ("safeName", json!(routes::safe_name(text)).to_string(), c["safe"].to_string());
                differ("isRel", routes::is_rel(text).to_string(), c["rel"].to_string());
            }
            "proxy" => { let p = proto::Proxy::parse(text); differ("proxy", json!([p.as_ref().map(proto::Proxy::origin), p.as_ref().map(proto::Proxy::host)]).to_string(), json!([c["r"], c["host"]]).to_string()); }
            "talk" => {
                use proto::{FromProxy as F, RelayError as R};
                let got = proto::read(text).map(|m| match m {
                    F::Question { v, nonce } => json!({ "t": "frage", "v": v, "nonce": nonce }), F::Welcome => json!({ "t": "willkommen" }), F::There(l) => json!({ "t": "da", "ids": l.iter().map(DeviceId::to_string).collect::<Vec<_>>() }),
                    F::Presence(id, da) => json!({ "t": "anwesend", "id": id.to_string(), "da": da }), F::Removed(id, proof) => { let mut m = json!({ "t": "getrennt", "id": id.to_string() }); if let Some(p) = proof { m["beweis"] = p.into(); } m }, F::Line { n, id, key } => json!({ "t": "leitung", "n": n, "id": id.to_string(), "key": key }),
                    F::Ok(n) => json!({ "t": "ok", "n": n }), F::Error(n, e) => json!({ "t": "fehler", "n": n, "code": match e { R::Offline => "offline", R::NotPaired => "nichtGekoppelt", R::UnknownInvite => "einladungUnbekannt", R::Overloaded => "ueberlastet", _ => "abgelehnt" } }),
                }).unwrap_or(Value::Null);
                differ("talk", got.to_string(), c["r"].to_string());
            }
            "state" => {
                let (raw, coll, mut ix) = (c["raw"].as_str().unwrap(), c["c"].as_str().unwrap(), 1.0);
                let s = apply(&State::default(), &mut ix, raw);
                let mut want = serde_json::to_value(State::default()).unwrap();
                want[coll] = c["r"].clone();
                match serde_json::from_value::<State>(want) {
                    Ok(w) => { let show = |s: &State| serde_json::to_value(s).unwrap()[coll].to_string(); differ("state", show(&s), show(&w)); }
                    Err(e) => differ("state", serde_json::to_value(&s).unwrap()[coll].to_string(), format!("passt nicht in den Typ ({e}): {}", c["r"])),
                }
                differ("indexing", format!("{ix}"), format!("{}", c["indexing"].as_f64().unwrap()));
            }
            "cert" => {
                let der: Vec<u8> = (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect();
                let got = spki_of(&der.into()).and_then(|s| DeviceId::of_spki(&s)).map(|i| i.to_string());
                // Zwei verschiedene Kennungen für dasselbe Zertifikat dürfen nie herauskommen. Nur gezählt wird, was hier durchgeht und dort nicht: OpenSSL prüft auch Laufzeit, Namen und ob der
                // Punkt auf der Kurve liegt. Hier fällt das erst auf, wenn die Unterschrift im Handschlag nicht stimmt (`tls_nimmt_nur_die_eine_gegenstelle`)
                match (got, c["r"]["ok"].as_str()) { (Some(g), Some(t)) => differ("cert", g, t.into()), (Some(_), None) => *n.entry("cert, nur hier angenommen".into()).or_default() += 1, (None, Some(_)) => *n.entry("cert, nur in TS angenommen".into()).or_default() += 1, _ => {} }
            }
            _ => unreachable!(),
        }
    }
    println!("verglichen: {n:?}");
    for (k, l) in &off { println!("{k}: {} Abweichungen", l.len()); for x in l.iter().filter(|x| std::env::var("WB_OHNE").map_or(true, |o| !x.contains(&o))).take(6) { println!("   {x}"); } }
    assert!(off.is_empty(), "{:?}", off.iter().map(|(k, l)| (k, l.len())).collect::<Vec<_>>());
}

/// Bytes, die an ein paar Stellen nicht mehr stimmen
fn bent(good: Vec<u8>) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0u8..4), 1..6).prop_map(move |l| {
        let mut b = good.clone();
        for (i, x, how) in l { if b.is_empty() { break; } let i = i.index(b.len()); match how { 0 => b[i] = x, 1 => { b.remove(i); } 2 => b.insert(i, x), _ => b.truncate(i) } }
        b
    })
}
proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    /// Zertifikat und Unterschrift: nie eine Panik, und was als Schlüssel durchgeht, ist immer einer in der üblichen Form
    #[test]
    fn wind_ausweis(c in bent(Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap().cert().to_vec()), s in bent(vec![0x30, 0x44, 2, 0x20, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 0x20, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2])) {
        if let Some(k) = spki_of(&c.into()) { prop_assert!(is_spki(&k) && k.len() == 91); }
        let _ = raw_signature(&s);
    }
    /// Was der Einladende auch schickt, das Handy endet mit einem Fehler oder bei den Ziffern, nie mit einer Panik und nie mit „gekoppelt“ ohne Ja
    #[test]
    fn wind_kopplung(b in prop::collection::vec(any::<u8>(), 0..300), kind in 0u8..9, len in any::<u16>(), honest in any::<bool>()) {
        let (a, me, secret) = (DeviceId::from_bytes([1; 32]), DeviceId::from_bytes([2; 32]), [3; 32]);
        let i = Invitation { proxy: proto::Proxy::parse("https://p.example").unwrap(), invite: String::new(), secret, peer: a, code: String::new() };
        let body = if honest { [&proof(&secret, "einladung", &a, &me)[..], &b].concat() } else { b };
        let sent = [&[if honest { 2 } else { kind }][..], &(if honest { body.len() as u16 } else { len }).to_be_bytes(), &body, &[kind, 0, 0], &[5, 0, 0]].concat();
        let r = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap().block_on(async {
            let (mut far, near) = tokio::io::duplex(1 << 17);
            far.write_all(&sent).await.unwrap();
            let (_keep, answer) = oneshot::channel();
            run_joiner(near, me, "Handy", &i, CancellationToken::new(), |_, _| {}, answer).await
        });
        prop_assert!(r.is_err());
    }
    /// Stand: rohe Bytes statt ordentlichem JSON. Danach gilt jede Grenze weiter, und die Adresse einer App zeigt nie woandershin
    #[test]
    fn wind_stand(raw in bent(br#"{"projects":{"set":[{"id":"p","name":"P","root":"C:\\p","dirs":["D:\\x"],"hue":3,"mark":"P","pinned":false,"hidden":false,"lastActivity":5e3}],"del":["q"],"order":[["p",""]]},"apps":{"set":[{"id":"w","projectId":"p","port":3000,"url":"http://localhost:3000/a?b#c","title":"A","process":"node"}]},"indexing":0.5}"#.to_vec()), at in any::<prop::sample::Index>(), evil in "(http|https|HTTP|ftp)://[a-z0-9.:@/\\\\\\[\\]#?%]{0,24}") {
        let mut ix = 1.0;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let apps = json!({ "apps": { "set": [{ "id": "w", "projectId": "p", "port": 3000 + at.index(3), "url": evil, "title": "", "process": "" }] } }).to_string();
        for t in [text, apps] {
            let s = apply(&State::default(), &mut ix, &t);
            prop_assert!((0.0..=1.0).contains(&ix) && s.projects.iter().all(|p| p.hue < 12));
            for a in s.apps.iter() { let u = url::Url::parse(&a.url).unwrap(); prop_assert!(matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) && u.port_or_known_default() == Some(a.port), "{}", a.url); }
        }
    }
    /// Zeilen aus dem Netz, zerschnitten, wo es am meisten weh tut
    #[test]
    fn wind_zeilen(raw in bent(r#"{"d":"a\ud83d\ude00b\\u12\ud83d","n":"x","s":[80,24]}"#.as_bytes().to_vec())) {
        let mut b = raw.clone();
        mend(&mut b);
        prop_assert_eq!(b.len(), raw.len());
        let mut j = Joiner::default();
        if let Ok(t) = std::str::from_utf8(&raw) { let _ = j.text(t); let _ = j.text(t); }
        let _ = (serde_json::from_slice::<Value>(&b).ok().map(|v| (routes::read_msg(&v), routes::soft(&TERM_SHAPE, v))), j.open());
    }
}
const TERM_SHAPE: routes::Shape = routes::text(1000);
