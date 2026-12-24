//! Zugfahrt: Der ganze Hub mit Steuerverbindung, Leitung, TLS und Eingaben in einem Netz, das alle paar Sekunden weg ist. Mit angehaltener Uhr, zwei Minuten dauern Sekunden.
use std::{collections::HashMap, path::PathBuf, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}}, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, time::{Instant, sleep}};
use tokio_tungstenite::tungstenite::{Message, handshake::server::{Request, Response}, protocol::CloseFrame};

use crate::{
    angriff::Shop, hub::*, ident::*, msg::Msg, net::{ConnectError, Line, Net, Route, Socket}, proto::{self, GO, Proxy}, sim::{Dice, Far, Glass, PANICS, until, watch_panics}, store::Store,
};

static TRACKS: LazyLock<Mutex<HashMap<u16, Arc<Track>>>> = LazyLock::new(Mutex::default);
pub(crate) fn track(port: u16) -> Option<Arc<Track>> { TRACKS.lock().unwrap().get(&port).cloned() }

/// Netz, Proxy und Werkbank in einem. Ein Funkloch kappt alles, oder es verschluckt alles, ohne dass es jemand merkt
pub(crate) struct Track { up: AtomicBool, silent: bool, far: Arc<Far>, host: Identity, /** dazu, ob der Handschlag schon durch ist */ lines: Mutex<Vec<(crate::sim::Line, Arc<AtomicBool>)>>, /** jeder Griff ins Netz */ opens: Mutex<Vec<Instant>>, /** so viele Leitungen standen schon */ stood: AtomicUsize, denies: Mutex<Denies>, /** wann zum ersten Mal */ refused: Mutex<Option<Instant>> }
/// Der Proxy lehnt ab
#[derive(Debug, Clone, Copy, PartialEq)]
enum Denies { Nothing, /** zu viele Verbindungen, schon beim Anmelden */ Login, /** der Zugangscode stimmt nicht (mehr) */ Code, /** zu viele Anwahlen; angemeldet bleibt das Gerät */ Dials }
impl Track {
    pub async fn open(self: Arc<Self>, proxy: &Proxy, path: &str, max: usize) -> Result<(Socket, Route), ConnectError> {
        self.opens.lock().unwrap().push(Instant::now());
        if self.denies(Denies::Login) { self.refuse(); sleep(Duration::from_millis(60)).await; return Err(ConnectError::Http(429)); }
        // Ohne Netz: Entweder weiß es das Gerät, oder das erste Paket geht so lange verloren, bis eines durchkommt
        while !self.up.load(Relaxed) { if !self.silent { sleep(Duration::from_millis(20)).await; return Err(ConnectError::Unreachable); } sleep(Duration::from_secs(1)).await; }
        sleep(Duration::from_millis(60)).await;
        if !self.up.load(Relaxed) { return Err(ConnectError::Unreachable); } // das Loch kam, während sie aufgebaut wurde
        let ((line, near, end), done) = (crate::sim::Line::new(u64::MAX), Arc::new(AtomicBool::new(false)));
        self.lines.lock().unwrap().push((line, done.clone()));
        tokio::spawn(async move { self.serve(end, done).await; });
        let here = Some(([127, 0, 0, 1], 9).into());
        Net::greet(proxy, path, max, Box::new(near), Route { local: here, far: here }).await
    }
    fn denies(&self, what: Denies) -> bool { *self.denies.lock().unwrap() == what }
    fn refuse(&self) { self.refused.lock().unwrap().get_or_insert(Instant::now()); }
    /// Alles, was gerade offen ist, stirbt: hörbar oder still. Mitten im Handschlag immer hörbar, denn er läuft auf einem Thread, und so lange steht die angehaltene Uhr
    fn hole(&self) {
        self.up.store(false, Relaxed);
        for (l, done) in self.lines.lock().unwrap().drain(..) { if self.silent && done.load(Relaxed) { l.mute.store(true, Relaxed); } else { l.cut.cancel(); } }
    }
    async fn serve(self: Arc<Self>, io: tokio::io::DuplexStream, done: Arc<AtomicBool>) -> Option<()> {
        let mut line = false;
        let route = |q: &Request, a: Response| { line = q.uri().path().starts_with(proto::LINE); Ok(a) };
        let mut ws = tokio_tungstenite::accept_hdr_async(Box::new(io) as Box<dyn crate::net::Io>, route).await.ok()?;
        if line {
            ws.send(Message::text(GO)).await.ok()?;
            let shop = Shop { cert: self.host.cert.clone(), key: self.host.signer.clone(), versions: vec![&rustls::version::TLS13], alpn: vec![b"h2".to_vec()], first: vec![1] };
            let mut tls = tokio_rustls::TlsAcceptor::from(shop.config()).accept(Line::new(ws, Route { local: None, far: None })).await.ok()?;
            tls.write_all(&shop.first).await.ok()?;
            tls.flush().await.ok()?;
            done.store(true, Relaxed);
            self.stood.fetch_add(1, Relaxed);
            self.far.clone().serve(tls).await;
            return None;
        }
        done.store(true, Relaxed);
        let mut say = async |v: Value| ws.send(Message::text(v.to_string())).await.ok();
        say(json!({ "t": "frage", "v": 1, "nonce": "n".repeat(43) })).await?;
        loop {
            let v: Value = match ws.next().await?.ok()? { Message::Text(t) => serde_json::from_str(&t).unwrap(), _ => continue };
            let id = self.host.id.to_string();
            let answer = match v["t"].as_str()? {
                "anmeldung" if self.denies(Denies::Code) => { self.refuse(); let _ = ws.close(Some(CloseFrame { code: proto::close::ACCESS.into(), reason: Default::default() })).await; return None; }
                "waehlen" if self.denies(Denies::Dials) => { self.refuse(); self.opens.lock().unwrap().push(Instant::now()); json!({ "t": "fehler", "n": v["n"], "code": "ueberlastet" }) }
                "anmeldung" => json!({ "t": "willkommen" }),
                "erlaubt" => json!({ "t": "da", "ids": [id] }),
                "waehlen" => json!({ "t": "leitung", "n": v["n"], "id": id, "key": "k".repeat(43) }),
                _ => continue,
            };
            ws.send(Message::text(answer.to_string())).await.ok()?;
        }
    }
}

#[derive(Default)]
struct Ears(Mutex<Vec<Unsent>>);
impl Events for Ears { fn changed(&self) {} fn message(&self, _k: MessageKind, _m: Msg) {} fn unsent(&self, lost: Unsent) { self.0.lock().unwrap().push(lost); } }

/// Ein Handy mit einer Gegenstelle auf dieser Strecke, schon verbunden
struct Seat { hub: Hub, track: Arc<Track>, ears: Arc<Ears>, pty: String, port: u16, dir: PathBuf }
impl Seat {
    async fn take(port: u16, silent: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("wb-zug-{}-{port}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let host = Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap();
        let (id, ears) = (host.id, Arc::new(Ears::default()));
        let track = Arc::new(Track { up: AtomicBool::new(true), silent, far: Far::new(None), host, lines: Mutex::default(), opens: Mutex::default(), stood: AtomicUsize::new(0), denies: Mutex::new(Denies::Nothing), refused: Mutex::new(None) });
        TRACKS.lock().unwrap().insert(port, track.clone());
        Store::new(&dir, &[7; 32]).unwrap().write("kopplungen.wbk", json!({ "v": 1, "peers": [{ "id": id.to_string(), "proxy": format!("http://127.0.0.1:{port}") }] }).to_string().as_bytes()).unwrap();
        let hub = Hub::new(Options { dir: dir.clone(), vault_key: [7; 32], device_name: "Handy".into(), signer: Arc::new(SoftKey::new(Duration::ZERO)), events: ears.clone(), runtime: tokio::runtime::Handle::current(), tls: None, times: Times::default(), standard: Standard::default() }).unwrap();
        hub.start();
        let me = Self { hub, track, ears, pty: crate::with_peer(&id.key(), "t"), port, dir };
        until("verbunden", || me.hub.peers()[0].status == PeerStatus::Connected).await;
        me
    }
    /// Reißt ab und geht gleich wieder
    fn cut(&self) { self.track.hole(); self.track.up.store(true, Relaxed); }
    /// Reißt ab und wartet, bis wieder eine Leitung steht. Der Status sagt das nicht, nach einem Abriss heißt es noch 6 s lang „verbunden“
    async fn cut_and_back(&self) { let had = self.track.stood.load(Relaxed); self.cut(); until("steht wieder", || self.track.stood.load(Relaxed) > had).await; }
    /// Abstände zwischen den Griffen ins Netz seit from
    fn gaps(&self, from: Instant) -> Vec<Duration> { let o: Vec<_> = self.track.opens.lock().unwrap().iter().copied().filter(|t| *t >= from).collect(); o.windows(2).map(|w| w[1] - w[0]).collect() }
}
impl Drop for Seat { fn drop(&mut self) { self.hub.close(); TRACKS.lock().unwrap().remove(&self.port); let _ = std::fs::remove_dir_all(&self.dir); } }

struct Trip { typed: usize, lost: usize, refused: usize, slowest: Duration, holes: u32 }
/// Zwei Minuten lang alle 2 bis 8 Sekunden ein Loch von 2 bis 8 Sekunden, und dabei tippt jemand ohne Pause
fn ride(seed: u64, silent: bool, watching: bool) -> Trip {
    watch_panics();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    let trip = rt.block_on(async {
        let mut d = Dice::new(seed);
        let seat = Seat::take(20_000 + seed as u16 * 4 + u16::from(silent) * 2 + u16::from(watching), silent).await;
        let (hub, track, ears, pty, far) = (&seat.hub, &seat.track, &seat.ears, seat.pty.clone(), &seat.track.far);
        let _eye = watching.then(|| hub.attach(&pty, Arc::new(Glass::default()), false));
        let (start, mut turn, mut holes, mut receipts) = (Instant::now(), Instant::now() + Duration::from_secs(3), 0, Vec::new());
        while start.elapsed() < Duration::from_secs(120) {
            sleep(Duration::from_millis(50 + d.roll(350))).await;
            let (text, at) = (format!("{};", receipts.len()), Instant::now());
            let r = hub.write(&pty, &text);
            receipts.push((text, tokio::spawn(async move { (r.await, at.elapsed()) })));
            if Instant::now() >= turn {
                turn = Instant::now() + Duration::from_millis(2000 + d.roll(6000));
                if track.up.load(Relaxed) { track.hole(); holes += 1; } else { track.up.store(true, Relaxed); }
            }
        }
        track.up.store(true, Relaxed);
        let mut trip = Trip { typed: receipts.len(), lost: 0, refused: 0, slowest: Duration::ZERO, holes };
        let mut missing = String::new();
        let mut all = Vec::new();
        for (text, r) in receipts { let (r, took) = r.await.unwrap(); all.push((text, r, took)); }
        let typed = far.world.lock().unwrap().typed.clone();
        let mut at = 0;
        for (text, r, took) in all {
            let arrived = typed.get(at) == Some(&text); // der Reihe nach und höchstens einmal
            at += usize::from(arrived);
            match r {
                Ok(()) => { assert!(arrived, "{text} bestätigt, aber nie angekommen"); trip.slowest = trip.slowest.max(took); }
                Err(e) => { missing.push_str(&text); if e.msg.key() == "remote.errLost" { trip.lost += 1; } else { assert!(!arrived, "{text} abgelehnt und doch angekommen"); trip.refused += 1; } }
            }
        }
        assert_eq!(at, typed.len(), "doppelt oder vertauscht: {typed:?}");
        // Nie still: Alles, was nicht bestätigt ist, wurde mit seinem Text gemeldet
        let told = || { let l = ears.0.lock().unwrap(); assert!(l.iter().all(|u| u.pty_id == pty && u.chars == u.text.chars().count() as u64)); let mut all: Vec<String> = l.iter().flat_map(|u| u.text.split_terminator(';').map(str::to_owned).collect::<Vec<_>>()).collect(); all.sort(); all };
        let mut want: Vec<String> = missing.split_terminator(';').map(str::to_owned).collect();
        want.sort();
        until("alles Verlorene ist gemeldet", || told() == want).await;
        trip
    });
    println!("Saat {seed}, {}, {}: {} Löcher, {} Eingaben, {} verloren, {} abgelehnt, längste bis zur Bestätigung {:?}", if silent { "still" } else { "hörbar" }, if watching { "Terminal offen" } else { "ohne Terminal" }, trip.holes, trip.typed, trip.lost, trip.refused, trip.slowest);
    assert_eq!(PANICS.load(Relaxed), 0);
    trip
}

#[test]
fn zug_im_tunnel() {
    let mut bad = 0;
    for seed in 1..=8 { for watching in [true, false] { let t = ride(seed, false, watching); assert!(t.holes >= 10); bad += t.lost + t.refused; } }
    assert_eq!(bad, 0, "Eingaben gingen nicht hinaus");
}
/// Dasselbe, aber niemand sagt dem Gerät, dass die Leitung tot ist. Verloren gehen darf hier etwas, still nie
#[test]
fn zug_im_tunnel_ohne_hinweis() {
    let (mut all, mut bad) = (0, 0);
    for seed in 1..=8 { let t = ride(seed, true, true); all += t.typed; bad += t.lost + t.refused; }
    println!("{bad} von {all} Eingaben kamen nicht sicher an, jede wurde gemeldet");
    assert!(bad * 5 < all, "{bad} von {all}");
}

fn paused<T>(f: impl Future<Output = T>) -> T { tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap().block_on(f) }

/// Hält keine Leitung lange, wächst der Abstand bis zur nächsten Anwahl auf 30 Sekunden. Wer auf sie wartet, wartet trotzdem nie so lange: höchstens 3 s bis zur Anmeldung (HURRY in relay.rs), 2 s bis
/// zur Anwahl (HURRY in client.rs), 1 s für Handschlag, ersten Stand und beide Schreiben des Auftrags. Danach gäbe ein Aufruf nach 8 und ein Auftrag nach 15 Sekunden auf, obwohl die Gegenstelle da ist
#[test]
fn kurze_leitungen_halten_niemanden_auf() {
    let mut slowest = Duration::ZERO;
    // Zwischen zwei Abrissen: fester Abstand um 0,7 s, oder erst, wenn die Leitung wieder so lange stand
    for (i, (gap, stood)) in [300, 500, 700, 900, 1200].into_iter().flat_map(|g| [(g, false), (g, true)]).enumerate() {
        for order in [true, false] {
            paused(async {
                let seat = Seat::take(21_000 + i as u16 * 2 + u16::from(order), false).await;
                for n in 1..=12 {
                    if stood { seat.cut_and_back().await; } else { seat.cut(); }
                    sleep(Duration::from_millis(gap)).await;
                    seat.cut();
                    sleep(Duration::from_millis(20)).await;
                    let at = Instant::now();
                    let done = if order { seat.hub.submit(&seat.pty, "x").await.map(|r| assert_eq!(r, Submitted::Sent)) } else { seat.hub.call("assetText", json!([crate::with_peer(crate::peer_of(&seat.pty), "a")])).await.map(drop) };
                    let took = at.elapsed();
                    assert!(done.is_ok() && took <= Duration::from_secs(6), "Abstand {gap} ms, stand dazwischen: {stood}, Auftrag: {order}, {n} mal zwei Abrisse: {:?} nach {took:?}", done.map_err(|e| e.msg.key().to_owned()));
                    slowest = slowest.max(took);
                }
            });
        }
    }
    println!("längste Wartezeit {slowest:?}");
}

/// Was eine offene App ohne Zutun abruft: Vorschaubilder und offene Ansichten, nach jedem Fehlschlag gleich wieder
fn busy_app(seat: &Seat) -> Vec<tokio::task::JoinHandle<()>> {
    let id = |x: &str| crate::with_peer(crate::peer_of(&seat.pty), x);
    let mut all: Vec<_> = (0..4).map(|n| { let (hub, id) = (seat.hub.clone(), id(&format!("bild{n}"))); tokio::spawn(async move { loop { let _ = hub.file(FileKind::Thumb, &id, None, None).await; sleep(Duration::from_millis(500)).await; } }) }).collect();
    let (hub, id) = (seat.hub.clone(), id("s"));
    all.push(tokio::spawn(async move { loop { let _ = hub.call("history", json!([id])).await; sleep(Duration::from_millis(500)).await; } }));
    all
}
/// Netz oder Proxy weg, die App offen, niemand tut etwas: Der Abstand wächst auf 30 s, auch wenn die App von selbst dauernd etwas abruft. Ein Auftrag verkürzt ihn, solange er wartet, danach wächst er wieder
#[test]
fn ohne_proxy_waechst_der_abstand() {
    for (i, (app, order)) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
        paused(async {
            let seat = Seat::take(22_000 + i as u16, false).await;
            // Vorher hielt schon länger nichts: Der Abstand ist groß
            for _ in 0..10 { seat.cut_and_back().await; sleep(Duration::from_millis(700)).await; }
            let _app = if app { busy_app(&seat) } else { vec![] };
            seat.track.hole();
            let from = Instant::now();
            if order {
                sleep(Duration::from_millis(20)).await;
                let r = seat.hub.submit(&seat.pty, "x").await;
                assert_eq!(r.unwrap_err().msg.key(), "remote.errOffline");
                let (took, gaps) = (from.elapsed(), seat.gaps(from));
                println!("App {app}: Auftrag gab nach {took:?} auf, Abstände bis dahin {gaps:?}");
                assert!(took >= Duration::from_secs(14) && gaps.iter().all(|g| *g <= Duration::from_secs(3)), "solange jemand wartet: {gaps:?}");
            }
            sleep(Duration::from_secs(600)).await;
            let gaps = seat.gaps(from);
            println!("App {app}, Auftrag {order}: {} Griffe ins Netz in 10 min: {gaps:?}", gaps.len() + 1);
            // Nach 6 s steht „nicht erreichbar“ da, und neue Aufrufe warten gar nicht erst; der letzte davor wartet noch 8 s, ein Auftrag 15 s. Dann gelten wieder 30 s, um bis zur Hälfte gestreut
            let late = seat.gaps(from + Duration::from_secs(17));
            assert!(late.iter().all(|g| *g >= Duration::from_secs(15)) && late.iter().any(|g| *g >= Duration::from_secs(20)), "App {app}, Auftrag {order}: {gaps:?}");
        });
    }
}

/// Sagt der Proxy nein, beschleunigt kein Wartender: Mit und ohne ihn gleich viele Versuche. Gezählt über sechs Läufe, denn jeder Abstand ist bis zur Hälfte gestreut, und in zwei Minuten passen
/// ohnehin nur vier bis acht. Zwei solche Summen weichen um etwa 6 % voneinander ab. Dazu kommen bei Dials rechnerisch 6 %, weil jeder neue Wartende den Abstand neu würfelt; kürzer als 18 s wird er
/// dadurch nie. 35 % sind mehr als das Vierfache dieser Streuung darüber. Zählte ein Wartender nach einer Absage wie sonst, wäre es fast das Vierfache an Versuchen
#[test]
fn eine_absage_vom_proxy_beschleunigt_niemand() {
    for (i, denies) in [Denies::Login, Denies::Code, Denies::Dials].into_iter().enumerate() {
        let count = |waits: bool| (0..6).map(|n| paused(async {
            let seat = Seat::take(23_000 + i as u16 * 20 + n * 2 + u16::from(waits), false).await;
            for _ in 0..10 { seat.cut_and_back().await; sleep(Duration::from_millis(700)).await; }
            *seat.track.denies.lock().unwrap() = denies;
            seat.cut();
            let mut app = if waits { busy_app(&seat) } else { vec![] };
            if waits { let (hub, pty) = (seat.hub.clone(), seat.pty.clone()); app.push(tokio::spawn(async move { loop { assert!(hub.submit(&pty, "x").await.is_err()); sleep(Duration::from_millis(200)).await; } })); }
            // Bis zur ersten Absage weiß das Gerät von nichts, und der erste Versuch darf eilen. Gezählt wird ab da, immer gleich lang
            until("abgelehnt", || seat.track.refused.lock().unwrap().is_some()).await;
            let from = seat.track.refused.lock().unwrap().unwrap();
            sleep(Duration::from_secs(120).saturating_sub(from.elapsed())).await;
            let gaps = seat.gaps(from);
            assert!(!app.iter().any(tokio::task::JoinHandle::is_finished));
            println!("{denies:?}, wartet jemand: {waits}: {gaps:?}");
            gaps.len()
        })).sum::<usize>();
        let (quiet, waiting) = (count(false), count(true));
        println!("Summe {denies:?} {quiet} {waiting}");
        assert!(waiting * 100 <= quiet * 135, "{denies:?}: {quiet} Griffe ins Netz in sechsmal 2 min, mit Wartenden {waiting}");
    }
}
