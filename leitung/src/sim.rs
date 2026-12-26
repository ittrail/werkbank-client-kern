//! Eine Gegenstelle zum Prüfen, im selben Prozess und mit angehaltener Uhr: Eine Stunde mit Abrissen dauert so Sekunden. Dazu eine, die nur Unsinn schickt.
use std::{collections::BTreeSet, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed}}, time::Duration};

use bytes::Bytes;
use h2::{RecvStream, server::SendResponse};
use http::{Request, Response};
use serde_json::{Value, json};
use tokio::{io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream}, sync::{Notify, watch}, time::{Instant, sleep}};
use tokio_util::sync::CancellationToken;

use crate::{client::*, hub::*, msg::Msg, proto::RelayError, state::{TermExit, TermInfo}, tls::TunnelError, wire::{Torn, Wire, push}};

/// Zufall mit festem Anfang: Ein Fehlschlag lässt sich wiederholen
pub(crate) struct Dice(u64);
impl Dice {
    pub fn new(seed: u64) -> Self { Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1) }
    pub fn roll(&mut self, n: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 % n }
}
pub(crate) static PANICS: AtomicUsize = AtomicUsize::new(0);
/// Eine Panik in einer Aufgabe oder einem Zuschauer lässt sonst keinen Test scheitern
pub(crate) fn watch_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| { let old = std::panic::take_hook(); std::panic::set_hook(Box::new(move |i| { PANICS.fetch_add(1, Relaxed); old(i); })); });
}

/* ---------------------------------------------------------------- Netz */

/// Eine Leitung, die sich kappen, verstummen und nach n Byte abreißen lässt
#[derive(Clone)]
pub(crate) struct Line { pub cut: CancellationToken, pub mute: Arc<AtomicBool>, left: Arc<AtomicU64> }
impl Line {
    pub fn new(left: u64) -> (Self, DuplexStream, DuplexStream) {
        let ((near, a), (b, far)) = (tokio::io::duplex(64 * 1024), tokio::io::duplex(64 * 1024));
        let l = Self { cut: CancellationToken::new(), mute: Arc::default(), left: Arc::new(AtomicU64::new(left)) };
        let ((mut ar, mut aw), (mut br, mut bw)) = (tokio::io::split(a), tokio::io::split(b));
        let (up, down) = (l.clone(), l.clone());
        tokio::spawn(async move { up.pump(&mut ar, &mut bw).await; });
        tokio::spawn(async move { down.pump(&mut br, &mut aw).await; });
        (l, near, far)
    }
    async fn pump(&self, r: &mut (impl AsyncReadExt + Unpin), w: &mut (impl AsyncWriteExt + Unpin)) {
        let copy = async {
            let mut b = vec![0; 16 * 1024];
            while let Ok(n) = r.read(&mut b).await {
                if n == 0 { break; }
                if self.mute.load(Relaxed) { continue; }
                let left = self.left.load(Relaxed);
                self.left.store(left.saturating_sub(n as u64), Relaxed);
                if w.write_all(&b[..n.min(left as usize)]).await.is_err() || (n as u64) >= left { break; }
            }
            self.cut.cancel();
        };
        tokio::select! { () = self.cut.cancelled() => {} () = copy => {} }
    }
}

/* ---------------------------------------------------------------- Die Werkbank drüben */

#[derive(Default)]
pub(crate) struct World {
    /// (Kennung, Titel), das Neueste vorne
    sessions: Vec<(u64, String)>,
    /// Gedrucktes in UTF-16-Einheiten seit dem Start des Feeds; Größen zählen 1 und stehen als None
    feed: Vec<Option<u16>>,
    feed_id: String,
    screen: Vec<u16>,
    pub typed: Vec<String>,
    run: (String, u64),
}
pub(crate) struct Far { /** dieses Gerät ist gerade nicht am Proxy angemeldet */ out: AtomicBool, /** neue Werkbank: nennt das Ende des Verlaufs */ ends: AtomicBool, pub world: Mutex<World>, news: watch::Sender<u64>, lines: Mutex<Vec<Line>>, pub away: AtomicBool, pub short: AtomicU64, pub evil: Option<Arc<dyn Fn() -> Value + Send + Sync>>, pub dials: AtomicUsize, pub forgotten: Notify, pub lost: AtomicUsize }
impl Far {
    pub fn new(evil: Option<Arc<dyn Fn() -> Value + Send + Sync>>) -> Arc<Self> {
        Arc::new(Self { out: AtomicBool::new(false), ends: AtomicBool::new(true), world: Mutex::new(World { feed_id: "feed-0000000".into(), ..World::default() }), news: watch::Sender::new(0), lines: Mutex::default(), away: AtomicBool::new(false), short: AtomicU64::new(u64::MAX), evil, dials: AtomicUsize::new(0), forgotten: Notify::new(), lost: AtomicUsize::new(0) })
    }
    fn change(&self, f: impl FnOnce(&mut World)) { f(&mut self.world.lock().unwrap()); self.news.send_modify(|n| *n += 1); }
    fn print(&self, units: &[u16]) { self.change(|w| { w.feed.extend(units.iter().map(|u| Some(*u))); w.screen.extend(units); }); }
    /// Beendet und neu gestartet: Eingaben und Terminalstellen von vorher kennt sie nicht mehr, der Bildschirm steht noch
    fn reboot(&self, n: u64) { self.cut(); self.change(|w| { w.run = Default::default(); w.feed_id = format!("feed-{n:07}"); w.feed = w.screen.iter().map(|u| Some(*u)).collect(); }); }
    fn cut(&self) { for l in self.lines.lock().unwrap().drain(..) { l.cut.cancel(); } }
    fn mute(&self) { for l in self.lines.lock().unwrap().iter() { l.mute.store(true, Relaxed); } }

    pub async fn serve(self: Arc<Self>, io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static) {
        let Ok(mut c) = h2::server::Builder::new().initial_window_size(256 * 1024).initial_connection_window_size(384 * 1024).handshake::<_, Bytes>(io).await else { return };
        while let Some(Ok((r, s))) = c.accept().await {
            let me = self.clone();
            tokio::spawn(async move { let _ = if me.evil.is_some() { me.nonsense(s).await } else { me.answer(r, s).await }; });
        }
    }
    async fn answer(self: Arc<Self>, r: Request<RecvStream>, mut s: SendResponse<Bytes>) -> Result<(), Torn> {
        let path = r.uri().path().to_owned();
        let ok = || Response::builder().status(200).body(()).unwrap();
        match path.split('/').nth(1).unwrap_or_default() {
            "hallo" => {
                assert_eq!((r.headers()["x-rolle"].to_str().unwrap(), r.headers()["x-protokoll"].to_str().unwrap()), ("client", "1"));
                let b = json!({ "name": "Fern", "version": "1.1.0", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } }).to_string();
                push(&mut s.send_response(ok(), false)?, b.into(), true).await
            }
            "stand" => {
                let (mut tx, mut news, mut was) = (s.send_response(ok(), false)?, self.news.subscribe(), None::<Vec<(u64, String)>>);
                loop {
                    let now = { news.borrow_and_update(); self.world.lock().unwrap().sessions.clone() };
                    if was.as_ref() != Some(&now) { push(&mut tx, (delta(was.as_deref(), &now).to_string() + "\n").into(), false).await?; was = Some(now); }
                    tokio::select! { r = news.changed() => if r.is_err() { return Ok(()); }, _ = std::future::poll_fn(|cx| tx.poll_reset(cx)) => return Ok(()) }
                    sleep(Duration::from_millis(400)).await;
                }
            }
            "eingabe" => {
                let run = r.headers()["x-lauf"].to_str().unwrap().to_owned();
                let mut tx = s.send_response(ok(), false)?;
                let last = { let mut w = self.world.lock().unwrap(); if w.run.0 != run { w.run = (run.clone(), 0); } w.run.1 };
                push(&mut tx, format!("{{\"a\":{last}}}\n").into(), false).await?;
                let (mut rx, mut buf) = (r.into_body(), Vec::new());
                while let Some(b) = rx.data().await {
                    let b = b?;
                    let _ = rx.flow_control().release_capacity(b.len());
                    buf.extend_from_slice(&b);
                    while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = buf.drain(..=i).collect();
                        let v: Value = serde_json::from_slice(&line).unwrap();
                        let a = {
                            let mut w = self.world.lock().unwrap();
                            if w.run.0 != run { return Ok(()); }
                            let n = v[0].as_u64().unwrap();
                            if n > w.run.1 { w.run.1 = n; if v[1] == "write" { w.typed.push(v[2][1].as_str().unwrap().to_owned()); } }
                            w.run.1
                        };
                        push(&mut tx, format!("{{\"a\":{a}}}\n").into(), false).await?;
                    }
                }
                Ok(())
            }
            "terminal" => {
                let from = r.headers().get("x-ab").and_then(|v| v.to_str().ok()?.split_once(':').map(|(a, b)| (a.to_owned(), b.parse::<usize>().unwrap())));
                let (mut tx, mut news) = (s.send_response(ok(), false)?, self.news.subscribe());
                let (id, mut at, hello, end) = { let w = self.world.lock().unwrap(); match from { Some((id, n)) if id == w.feed_id => { assert!(n <= w.feed.len(), "mehr gezählt, als es gab"); (id, n, "w", w.feed.len()) } _ => (w.feed_id.clone(), 0, "n", w.feed.len()) } };
                push(&mut tx, format!("{{\"{hello}\":\"{id}\"}}\n").into(), false).await?;
                if self.ends.load(Relaxed) { push(&mut tx, format!("{{\"v\":{end}}}\n").into(), false).await?; }
                loop {
                    news.borrow_and_update();
                    loop {
                        let (part, size) = {
                            let w = self.world.lock().unwrap();
                            if w.feed_id != id { return Ok(()); }
                            let rest = &w.feed[at..];
                            // Ungerade Stücke, damit Emojis zerschnitten werden
                            (rest.iter().take(7).map_while(|u| *u).collect::<Vec<u16>>(), rest.first() == Some(&None))
                        };
                        if size { at += 1; push(&mut tx, "{\"s\":[80,24]}\n".into(), false).await?; continue; }
                        if part.is_empty() { break; }
                        at += part.len();
                        let text: String = part.iter().map(|u| format!("\\u{u:04x}")).collect();
                        push(&mut tx, format!("{{\"d\":\"{text}\"}}\n").into(), false).await?;
                    }
                    tokio::select! { r = news.changed() => if r.is_err() { return Ok(()); }, _ = std::future::poll_fn(|cx| tx.poll_reset(cx)) => return Ok(()) }
                }
            }
            _ => push(&mut s.send_response(ok(), false)?, json!({ "v": path }).to_string().into(), true).await,
        }
    }
    /// Alles kann kommen: jeder Status, jede Länge, Zeilen, die fast stimmen, mitten darin Schluss
    async fn nonsense(self: Arc<Self>, mut s: SendResponse<Bytes>) -> Result<(), Torn> {
        let make = self.evil.as_ref().ok_or(Torn)?;
        let mut d = Dice::new(self.dials.fetch_add(1, Relaxed) as u64 * 7919 + 3);
        let status = [200, 200, 200, 200, 206, 204, 403, 404, 416, 500][d.roll(10) as usize];
        let mut r = Response::builder().status(status).header("content-type", "x\u{e9}/y".as_bytes());
        if d.roll(3) == 0 { r = r.header("content-range", "bytes x-y/z"); }
        let mut tx = s.send_response(r.body(()).unwrap(), false)?;
        for _ in 0..d.roll(40) {
            let v = make();
            let line = match d.roll(12) {
                0 => json!({ "t": "stand", "x": v }), 1 => json!({ "t": "freigabe", "x": v }), 2 => json!({ "t": "term", "x": v }), 3 => json!({ "t": "ende", "x": v }),
                4 => json!({ "d": v }), 5 => json!({ "s": v }), 6 => json!({ "n": v }), 7 => json!({ "e": v }), 8 => json!({ "a": d.roll(1 << 40) }),
                9 => json!({ "name": v, "version": "1", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } }),
                10 => json!({ "v": v }), _ => v,
            };
            let mut line = line.to_string().into_bytes();
            if d.roll(8) == 0 { let i = d.roll(line.len() as u64) as usize; line[i] = d.roll(256) as u8; }
            if d.roll(6) > 0 { line.push(b'\n'); }
            push(&mut tx, line.into(), false).await?;
            if d.roll(10) == 0 { tx.send_reset(h2::Reason::PROTOCOL_ERROR); return Ok(()); }
        }
        if d.roll(2) == 0 { push(&mut tx, Bytes::new(), true).await?; } else { sleep(Duration::from_secs(d.roll(60))).await; }
        Ok(())
    }
}
fn entry(id: u64, title: &str) -> Value { json!({ "id": id.to_string(), "projectId": "p", "title": title }) }
/// Unterschied, wie ihn sync.ts schickt: Neues kommt ganz nach vorne, Geändertes behält seinen Platz
fn delta(was: Option<&[(u64, String)]>, now: &[(u64, String)]) -> Value {
    let Some(was) = was else {
        return json!({ "t": "stand", "x": { "projects": { "set": [{ "id": "p", "name": "P", "root": "C:\\p" }] }, "sessions": { "set": now.iter().map(|(id, t)| entry(*id, t)).collect::<Vec<_>>() }, "indexing": 0.5 } });
    };
    let (old, new): (BTreeSet<u64>, BTreeSet<u64>) = (was.iter().map(|x| x.0).collect(), now.iter().map(|x| x.0).collect());
    let set: Vec<Value> = now.iter().filter(|x| !was.contains(x)).map(|(id, t)| entry(*id, t)).collect();
    let order: Vec<Value> = now.iter().enumerate().filter(|(_, x)| !old.contains(&x.0)).map(|(i, x)| json!([x.0.to_string(), if i == 0 { String::new() } else { now[i - 1].0.to_string() }])).collect();
    json!({ "t": "stand", "x": { "sessions": { "set": set, "del": old.difference(&new).map(|x| x.to_string()).collect::<Vec<_>>(), "order": order } } })
}

/* ---------------------------------------------------------------- Diese Seite */

struct Desk(Arc<Far>);
impl Owner for Desk {
    fn dial(&self) -> Later<Result<Wire, DialError>> {
        let far = self.0.clone();
        Box::pin(async move {
            far.dials.fetch_add(1, Relaxed);
            sleep(Duration::from_millis(80)).await;
            if far.out.load(Relaxed) { return Err(DialError::NoLogin); }
            if far.away.load(Relaxed) { return Err(DialError::Relay(RelayError::Offline)); }
            let (l, near, end) = Line::new(far.short.load(Relaxed));
            far.lines.lock().unwrap().push(l);
            tokio::spawn(far.serve(end));
            Ok(Wire { io: Box::new(near), route: None })
        })
    }
    fn name(&self) -> String { "Fern".into() }
    fn change(&self) {}
    fn hello(&self, _name: &str, _version: &str, _system: Option<&str>) {}
    fn term(&self, _t: TermInfo) {}
    fn exit(&self, _e: TermExit) {}
    fn terms(&self, _all: Vec<TermInfo>) {}
    fn failed(&self, e: DialError) { assert_ne!(e, DialError::Tunnel(TunnelError::Refused)); }
    fn forgotten(&self) { self.0.forgotten.notify_one(); }
    fn unsent(&self, lost: Vec<(String, String, u64)>, why: Msg) { if why.key() == "remote.errLost" { self.0.lost.fetch_add(lost[0].2 as usize, Relaxed); } }
    fn wanted(&self) {}
    fn doubt(&self) {}
}
#[derive(Default)]
pub(crate) struct Glass { text: Mutex<String>, resets: AtomicUsize, /** seit dem letzten Neuanfang noch nicht alles da */ waiting: AtomicBool }
impl TermSink for Glass {
    fn reset(&self) { self.resets.fetch_add(1, Relaxed); self.waiting.store(true, Relaxed); self.text.lock().unwrap().clear(); }
    fn data(&self, t: &str) { self.text.lock().unwrap().push_str(t); }
    fn size(&self, _c: u16, _r: u16, _mine: bool, _by: &str) {}
    fn resumed(&self) { self.waiting.store(true, Relaxed); }
    fn caught_up(&self) { assert!(self.waiting.swap(false, Relaxed), "zweimal zu Ende"); }
    fn ended(&self, _code: i64) {}
}
/// Eine Zeile aus `/eingabe`: Nummer, Methode, Argumente. Das Vierte gehört nur zu `write`, siehe [`Peer::asked`]
pub(crate) fn input(line: &[u8]) -> (u64, String, Vec<Value>) {
    let v: Value = serde_json::from_slice(line).unwrap();
    (v[0].as_u64().unwrap(), v[1].as_str().unwrap().to_owned(), v[2].as_array().unwrap().clone())
}
/// Der Zuschauer eines Terminals ist ein echter Thread, und die angehaltene Uhr springt ihm davon: Auf einem ausgelasteten Rechner sind 300 Sekunden vorbei, bevor er einmal an der Reihe war.
/// Darum gilt etwas erst als ausgeblieben, wenn auch 20 echte Sekunden vergangen sind.
pub(crate) async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let (end, real) = (Instant::now() + Duration::from_secs(300), std::time::Instant::now());
    while !ok() { assert!(Instant::now() < end || real.elapsed() < Duration::from_secs(20), "nicht eingetreten: {what}"); sleep(Duration::from_millis(20)).await; std::thread::yield_now(); }
}

/// Eine Stunde Arbeit mit Abrissen aller Art. Danach stimmt der Stand, steht im Terminal genau das Gedruckte, ist nichts doppelt getippt und nichts liegen geblieben.
#[test]
fn eine_stunde_mit_abrissen() { for seed in 1..=4 { hour(seed); } }
fn hour(seed: u64) {
    watch_panics();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    rt.block_on(async {
        let (far, mut d, start) = (Far::new(None), Dice::new(seed), Instant::now());
        far.ends.store(seed.is_multiple_of(2), Relaxed);
        far.change(|w| w.sessions = (0..20).map(|i| (i, format!("Sitzung {i}"))).collect());
        let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(far.clone())), Default::default(), None, 0);
        peer.there(There::Yes);
        until("verbunden", || peer.connected()).await;
        let idle = tokio::runtime::Handle::current().metrics().num_alive_tasks();
        let glass = Arc::new(Glass::default());
        let mut stop = peer.attach("t", glass.clone(), false);
        let (mut receipts, mut next, mut tears, mut reboots, mut away, mut waits) = (Vec::new(), 100, 0u32, 0u64, None::<Instant>, Vec::new());
        while start.elapsed() < Duration::from_secs(3600) {
            sleep(Duration::from_millis(d.roll(700))).await;
            match d.roll(40) {
                0..=11 => { // halbe Emojis, wo die Stücke gerade enden
                    let text: Vec<u16> = format!("{next}🙂\u{1b}[1mä\r\n🙂🙂").encode_utf16().collect();
                    let at = d.roll(text.len() as u64) as usize;
                    far.print(&text[..at]); if d.roll(2) == 0 { sleep(Duration::from_millis(d.roll(50))).await; } far.print(&text[at..]);
                    if d.roll(9) == 0 { far.change(|w| w.feed.push(None)); }
                }
                12..=22 => { let x = format!("{}", receipts.len()); receipts.push((x.clone(), Instant::now(), peer.write("t", &x))); }
                23..=26 => { next += 1; let n = next; far.change(|w| w.sessions.insert(0, (n, "neu".into()))); }
                27..=29 => { let i = d.roll(20) as usize; far.change(|w| { if let Some(x) = w.sessions.get_mut(i) { x.1.push('!'); } }); }
                30 => { let i = d.roll(20) as usize; far.change(|w| if w.sessions.len() > 25 { w.sessions.remove(i); }); }
                31 => { far.cut(); tears += 1; }
                32 => { far.short.store(1 + d.roll(30_000), Relaxed); tears += 1; } // die nächsten reißen von selbst
                33 => { far.mute(); tears += 1; if d.roll(2) == 0 { peer.check(); } }
                34 => far.short.store(u64::MAX, Relaxed),
                35 if away.is_none() && d.roll(2) == 0 => { far.away.store(true, Relaxed); far.cut(); peer.there(There::No); away = Some(Instant::now() + Duration::from_secs(1 + d.roll(90))); tears += 1; }
                36 if d.roll(4) == 0 => { reboots += 1; far.reboot(reboots); tears += 1; }
                37 => { let p = peer.clone(); waits.push(tokio::spawn(async move { let t = Instant::now(); let r = p.call("seen", vec![]).await; (t.elapsed(), r.is_ok()) })); }
                38 if d.roll(3) == 0 => { stop.cancel(); stop = peer.attach("t", glass.clone(), true); }
                39 if d.roll(6) == 0 => { peer.pause(true); sleep(Duration::from_secs(d.roll(120))).await; assert!(!peer.connected()); peer.pause(false); tears += 1; }
                _ => {}
            }
            if away.is_some_and(|t| t < Instant::now()) { away = None; far.away.store(false, Relaxed); peer.there(There::Yes); }
        }
        far.away.store(false, Relaxed); far.short.store(u64::MAX, Relaxed); far.cut(); peer.there(There::Yes);
        until("wieder verbunden", || peer.connected()).await;
        assert!(tears > 200, "nur {tears} Abrisse");

        let want: Vec<(String, String)> = far.world.lock().unwrap().sessions.iter().map(|(id, t)| (id.to_string(), t.clone())).collect();
        until("Stand", || peer.state().sessions.iter().map(|s| (s.id.clone(), s.title.clone())).collect::<Vec<_>>() == want).await;
        let screen = String::from_utf16(&far.world.lock().unwrap().screen).unwrap();
        until("Terminal", || *glass.text.lock().unwrap() == screen).await;
        until("Ende des Verlaufs", || !glass.waiting.load(Relaxed)).await;
        assert!(glass.resets.load(Relaxed) as u64 <= reboots + 1, "neu angefangen nur, wenn drüben alles neu ist: {} bei {reboots} Neustarts", glass.resets.load(Relaxed));

        let (typed, mut at, mut refused, mut lost) = (far.world.lock().unwrap().typed.clone(), 0, 0, 0);
        for (x, _, r) in receipts {
            let arrived = typed.get(at) == Some(&x); // der Reihe nach und höchstens einmal
            at += usize::from(arrived);
            match r.await.expect("jede Quittung kommt") { Ok(()) => assert!(arrived, "{x} bestätigt, aber nie angekommen"), Err(e) if e.msg.key() == "remote.errOffline" => { assert!(!arrived, "{x} abgelehnt und doch angekommen"); refused += 1; } Err(_) => lost += 1 }
        }
        assert_eq!(at, typed.len(), "doppelt oder vertauscht: {typed:?}");
        assert_eq!(lost == 0, far.lost.load(Relaxed) == 0, "Verlorenes wird gemeldet, und nur das");
        for w in waits { let (took, _) = w.await.expect("Aufruf"); assert!(took <= Duration::from_secs(40), "{took:?}"); }

        println!("Saat {seed}: {} min, {tears} Abrisse, {reboots} Neustarts, {} Anwahlen, {} getippt, {refused} ohne Verbindung abgelehnt, {lost} als verloren gemeldet, {} Zeichen Terminal, {} Zustände", start.elapsed().as_secs() / 60, far.dials.load(Relaxed), typed.len(), screen.len(), far.news.borrow().to_owned());
        // Nichts bleibt liegen: weder Aufgaben noch Leitungen
        stop.cancel();
        until("aufgeräumt", || tokio::runtime::Handle::current().metrics().num_alive_tasks() <= idle + 2).await;
        peer.close();
        far.cut();
        until("alles beendet", || tokio::runtime::Handle::current().metrics().num_alive_tasks() == 0).await;
    });
    assert_eq!(PANICS.load(Relaxed), 0);
}

/// Der Proxy meldet „da“, während eine Anwahl von vor der Anmeldung gerade scheitert. Sonst käme die nächste erst nach einer Minute
#[tokio::test(start_paused = true)]
async fn da_waehrend_die_anwahl_scheitert() {
    let far = Far::new(None);
    far.out.store(true, Relaxed);
    let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(far.clone())), Default::default(), None, 0);
    peer.there(There::Yes);
    sleep(Duration::from_millis(40)).await;
    peer.there(There::Yes);
    sleep(Duration::from_millis(60)).await;
    far.out.store(false, Relaxed);
    let since = Instant::now();
    until("verbunden", || peer.connected()).await;
    assert!(since.elapsed() < Duration::from_secs(5), "erst nach {:?}", since.elapsed());
    peer.close();
}

/// Die Oberfläche hängt, bis sich alles staut, und genau dann reißt die Leitung. Nichts fehlt danach, nichts steht doppelt da
#[test]
fn zuschauer_haengt_beim_abriss() {
    #[derive(Default)]
    struct Stuck { glass: Glass, shut: Mutex<bool>, open: std::sync::Condvar }
    impl Stuck {
        fn hold(&self, on: bool) { *self.shut.lock().unwrap() = on; self.open.notify_all(); }
        fn wait(&self) { drop(self.open.wait_while(self.shut.lock().unwrap(), |s| *s).unwrap()); }
    }
    impl TermSink for Stuck {
        fn reset(&self) { self.wait(); self.glass.reset(); }
        fn data(&self, t: &str) { self.wait(); self.glass.data(t); }
        fn size(&self, _c: u16, _r: u16, _mine: bool, _by: &str) {}
        fn resumed(&self) { self.wait(); self.glass.resumed(); }
        fn caught_up(&self) { self.wait(); self.glass.caught_up(); }
        fn ended(&self, _code: i64) {}
    }
    watch_panics();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    rt.block_on(async {
        let (far, glass) = (Far::new(None), Arc::new(Stuck::default()));
        let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(far.clone())), Default::default(), None, 0);
        peer.there(There::Yes);
        until("verbunden", || peer.connected()).await;
        let _stop = peer.attach("t", glass.clone(), false).drop_guard();
        for round in 0..20u64 {
            glass.hold(true);
            // Je Runde ein anderer Rest, damit der Stau einmal vor Text, einmal vor einer Größe und einmal vor einem Neuanfang steht
            let text: Vec<u16> = (0..1000 + round * 3).map(|i| format!("{round}.{i}🙂")).collect::<String>().encode_utf16().collect();
            for part in text.chunks(500) { far.print(part); far.change(|w| w.feed.push(None)); }
            sleep(Duration::from_secs(2)).await;
            if round % 4 == 3 { far.reboot(round); } else { far.cut(); }
            sleep(Duration::from_secs(1)).await;
            glass.hold(false);
            let screen = String::from_utf16(&far.world.lock().unwrap().screen).unwrap();
            until("alles zu sehen", || *glass.glass.text.lock().unwrap() == screen).await;
        }
        assert_eq!(glass.glass.resets.load(Relaxed), 6, "einmal am Anfang und einmal je Neustart drüben");
        until("Ende des Verlaufs", || !glass.glass.waiting.load(Relaxed)).await;
        peer.close();
        far.cut();
    });
    assert_eq!(PANICS.load(Relaxed), 0);
}

/// Eine bewiesene Gegenstelle ist trotzdem fremd: Was immer sie schickt, hier fällt nichts um, und es kostet weder Speicher noch ewige Wartezeit
#[test]
fn boesartige_gegenstelle() {
    use proptest::{strategy::{Strategy, ValueTree}, test_runner::TestRunner};
    watch_panics();
    let runner = Mutex::new(TestRunner::deterministic());
    let evil: Arc<dyn Fn() -> Value + Send + Sync> = Arc::new(move || crate::tests::junk().new_tree(&mut runner.lock().unwrap()).unwrap().current());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    rt.block_on(async {
        let far = Far::new(Some(evil));
        let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(far.clone())), Default::default(), None, 0);
        for i in 0..400u64 {
            peer.there(There::Yes);
            let glass = Arc::new(Glass::default());
            let _t = peer.attach(&format!("t{}", i % 5), glass, i % 2 == 0).drop_guard();
            drop(peer.write("t", "x"));
            let start = Instant::now();
            // Auch neben der schlechten Sitzung: Aufruf, Datei und Tunnel direkt
            let (call, file, up) = tokio::join!(peer.call("history", vec![]), peer.file(FileKind::Asset, "a", None, Some("bytes=0-")), peer.upload("p", "n", 100_000, tokio::io::repeat(1), |_| {}));
            drop((call, up));
            if let Ok(mut f) = file { while let Ok(Some(_)) = tokio::time::timeout(Duration::from_secs(300), f.body.chunk()).await.expect("hängt") {} }
            assert!(start.elapsed() < Duration::from_secs(700), "{:?}", start.elapsed());
            assert!(peer.state().sessions.len() < 1000);
            sleep(Duration::from_secs(3)).await;
        }
        println!("{} Antworten voller Unsinn", far.dials.load(Relaxed));
        peer.close();
        far.cut();
        until("alles beendet", || tokio::runtime::Handle::current().metrics().num_alive_tasks() == 0).await;
    });
    assert_eq!(PANICS.load(Relaxed), 0);
}

