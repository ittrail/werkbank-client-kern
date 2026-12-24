//! Aufträge abschicken: Kein Enter landet in einer Freigabe, die niemand erteilt hat, und kein Auftrag läuft zweimal. Gegen eine Werkbank, die selbst prüft, und eine bis 1.1.x.
use std::{sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}}, time::Duration};

use bytes::Bytes;
use h2::{RecvStream, server::SendResponse};
use http::{Request, Response};
use serde_json::{Value, json};
use tokio::{io::DuplexStream, sync::{Notify, watch}, time::{Instant, sleep, timeout}};
use tokio_util::sync::CancellationToken;

use crate::{client::*, hub::Submitted::{self, *}, msg::{Msg, Result}, state::{TermExit, TermInfo}, wire::{Lines, Torn, Wire, push}};

/// Wann am PC die Freigabe aufgeht
#[derive(Debug, Clone, Copy, PartialEq)]
enum Opens { Never, /** vor dem Einfügen */ Before, /** zwischen Einfügen und Enter */ Between }
/// Wo die Leitung reißt
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cuts { Never, /** gleich nach dem Einfügen, bevor es quittiert ist */ Pasted, /** wenn es quittiert ist, vor dem Enter */ Acked, /** nach dem Enter, vor der Quittung */ Entered }
struct Pc {
    /// Prüft selbst (ab `can: ["submit"]`)
    can: bool,
    opens: Opens,
    /// So viel später erfährt das Handy davon
    lag: Duration,
    cuts: Mutex<Cuts>,
    asks: AtomicBool,
    /// Was im Terminal ankam, der Reihe nach
    typed: Mutex<Vec<String>>,
    /// Freigaben, die ein Enter erteilt hat
    granted: AtomicUsize,
    news: watch::Sender<bool>,
    line: Mutex<CancellationToken>,
    dials: AtomicUsize,
    run: Mutex<(String, u64)>,
    /// Quittungen bleiben aus, solange das gilt
    deaf: watch::Sender<bool>,
    /// Legt ordentlich auf: nimmt auf dieser Leitung nichts Neues mehr an, was läuft, läuft weiter
    closes: Arc<Notify>,
}
impl Pc {
    fn new(can: bool, opens: Opens, lag: u64, cuts: Cuts) -> Arc<Self> {
        let asks = opens == Opens::Before;
        let pc = Arc::new(Self { can, opens, lag: Duration::from_millis(lag), cuts: Mutex::new(cuts), asks: AtomicBool::new(false), typed: Mutex::default(), granted: AtomicUsize::new(0), news: watch::Sender::new(false), line: Mutex::default(), dials: AtomicUsize::new(0), run: Mutex::default(), deaf: watch::Sender::new(false), closes: Arc::default() });
        if asks { pc.ask(); }
        pc
    }
    fn ask(self: &Arc<Self>) {
        self.asks.store(true, Relaxed);
        let me = self.clone();
        if me.lag.is_zero() { me.news.send_replace(true); } else { tokio::spawn(async move { sleep(me.lag).await; me.news.send_replace(true); }); }
    }
    fn cut(&self, at: Cuts) -> bool { let mut c = self.cuts.lock().unwrap(); let hit = *c == at; if hit { *c = Cuts::Never; self.line.lock().unwrap().cancel(); } hit }
    fn type_in(self: &Arc<Self>, x: &str) {
        self.typed.lock().unwrap().push(x.to_owned());
        if x == "\r" { if self.asks.load(Relaxed) { self.granted.fetch_add(1, Relaxed); } } else if self.opens == Opens::Between { self.ask(); }
    }
    /// Eine Abschrift: Eine Sperre im Vergleich hielte noch, wenn die Meldung dazu entsteht, und der Test hinge, statt rot zu sein
    fn all(&self) -> Vec<String> { self.typed.lock().unwrap().clone() }
    fn count(&self, x: &str) -> usize { self.all().iter().filter(|t| t.contains(x)).count() }

    async fn serve(self: Arc<Self>, io: DuplexStream, line: CancellationToken) {
        let mut c = h2::server::handshake(io).await.unwrap();
        let work = async {
            loop {
                tokio::select! {
                    () = self.closes.notified() => c.graceful_shutdown(),
                    x = c.accept() => { let Some(Ok((r, s))) = x else { return }; tokio::spawn(line.clone().run_until_cancelled_owned(self.clone().answer(r, s))); }
                }
            }
        };
        line.run_until_cancelled(work).await;
    }
    async fn answer(self: Arc<Self>, r: Request<RecvStream>, mut s: SendResponse<Bytes>) -> Option<()> {
        let path = r.uri().path().to_owned();
        let ok = || Response::new(());
        match &*path {
            "/hallo" => {
                let mut hello = json!({ "name": "Fern", "version": "1", "protocol": 1, "granted": { "projects": "alle", "level": "arbeiten" } });
                if self.can { hello["can"] = json!(["fliegen", "submit"]); }
                push(&mut s.send_response(ok(), false).ok()?, hello.to_string().into(), true).await.ok()
            }
            "/stand" => {
                let (mut tx, mut news) = (s.send_response(ok(), false).ok()?, self.news.subscribe());
                loop {
                    let waits = *news.borrow_and_update();
                    let session = json!({ "id": "s", "projectId": "p", "title": "S", "ptyId": "t", "live": { "pid": 1, "status": if waits { "waiting" } else { "idle" }, "where": "hier", "startedAt": 1, "statusAt": 1 } });
                    let line = json!({ "t": "stand", "x": { "projects": { "set": [{ "id": "p", "name": "P", "root": "C:\\p" }] }, "sessions": { "set": [session] } } });
                    push(&mut tx, (line.to_string() + "\n").into(), false).await.ok()?;
                    news.changed().await.ok()?;
                }
            }
            "/eingabe" => {
                let run = r.headers()["x-lauf"].to_str().ok()?.to_owned();
                let mut tx = s.send_response(ok(), false).ok()?;
                let last = { let mut w = self.run.lock().unwrap(); if w.0 != run { *w = (run, 0); } w.1 };
                push(&mut tx, format!("{{\"a\":{last}}}\n").into(), false).await.ok()?;
                let mut lines = Lines::new(Response::new(r.into_body()), 1_000_000);
                while let Some(l) = lines.next().await {
                    let (n, method, args): (u64, String, Vec<Value>) = serde_json::from_slice(&l).unwrap();
                    if n <= self.run.lock().unwrap().1 { continue; }
                    self.run.lock().unwrap().1 = n;
                    if method == "write" {
                        let x = args[1].as_str().unwrap();
                        self.type_in(x);
                        if self.cut(if x == "\r" { Cuts::Entered } else { Cuts::Pasted }) { return None; }
                    }
                    let _ = self.deaf.subscribe().wait_for(|d| !d).await;
                    push(&mut tx, format!("{{\"a\":{n}}}\n").into(), false).await.ok()?;
                    if method == "write" && args[1] != "\r" { sleep(Duration::from_millis(50)).await; self.cut(Cuts::Acked); }
                }
                Some(())
            }
            // So, wie es im Vertrag steht: prüfen, einfügen, warten, prüfen, Enter. Nach dem Einfügen gibt es keinen Fehler mehr
            "/ruf/submit" => {
                assert!(self.can, "eine alte Werkbank kennt das nicht");
                let args: (String, String) = serde_json::from_slice(&crate::wire::read_all(Request::into_body(r).pipe(), 5_000_000).await.ok()?).unwrap();
                if self.asks.load(Relaxed) { return push(&mut s.send_response(Response::builder().status(503).body(()).unwrap(), false).ok()?, json!({ "e": { "k": "remote.errAsks" } }).to_string().into(), true).await.ok(); }
                // Was angefangen hat, läuft zu Ende, auch ohne Leitung
                let me = self.clone();
                let run = tokio::spawn(async move {
                    if !args.1.is_empty() { me.type_in(&args.1); me.cut(Cuts::Pasted); }
                    sleep(Duration::from_millis(300)).await;
                    if me.asks.load(Relaxed) { return "pasted"; }
                    me.type_in("\r");
                    me.cut(Cuts::Entered);
                    "sent"
                });
                let v = run.await.unwrap();
                push(&mut s.send_response(ok(), false).ok()?, json!({ "v": v }).to_string().into(), true).await.ok()
            }
            _ => std::future::pending().await,
        }
    }
}
trait Pipe: Sized { fn pipe(self) -> Response<Self> { Response::new(self) } }
impl Pipe for RecvStream {}

struct Desk { pc: Arc<Pc>, unsent: Mutex<Vec<(String, String, u64)>> }
impl Owner for Desk {
    fn dial(&self) -> Later<std::result::Result<Wire, DialError>> {
        let pc = self.pc.clone();
        Box::pin(async move {
            pc.dials.fetch_add(1, Relaxed);
            sleep(Duration::from_millis(100)).await;
            let ((near, far), line) = (tokio::io::duplex(1 << 20), CancellationToken::new());
            *pc.line.lock().unwrap() = line.clone();
            tokio::spawn(pc.serve(far, line));
            Ok(Wire { io: Box::new(near), route: None })
        })
    }
    fn name(&self) -> String { "Fern".into() }
    fn change(&self) {}
    fn hello(&self, _name: &str, _version: &str, _system: Option<&str>) {}
    fn term(&self, _t: TermInfo) {}
    fn exit(&self, _e: TermExit) {}
    fn terms(&self, _all: Vec<TermInfo>) {}
    fn failed(&self, _e: DialError) {}
    fn forgotten(&self) {}
    fn unsent(&self, lost: Vec<(String, String, u64)>, _why: Msg) { self.unsent.lock().unwrap().extend(lost); }
    fn wanted(&self) {}
    fn doubt(&self) {}
}
async fn meet(pc: &Arc<Pc>) -> (Arc<Peer>, Arc<Desk>) {
    let desk = Arc::new(Desk { pc: pc.clone(), unsent: Mutex::default() });
    let peer = Peer::new(&tokio::runtime::Handle::current(), desk.clone(), Default::default(), None, 0);
    peer.there(There::Yes);
    back(&peer).await;
    (peer, desk)
}
async fn back(peer: &Peer) { timeout(Duration::from_secs(60), async { while !peer.connected() { sleep(Duration::from_millis(5)).await; } }).await.expect("verbunden"); }
fn said(r: &Result<Submitted>) -> &str { match r { Ok(Sent) => "abgeschickt", Ok(Pasted) => "eingefügt", Err(e) => e.msg.key() } }

/// Die Freigabe geht vor dem Einfügen auf, dazwischen oder gar nicht, und das Handy erfährt es gleich oder spät
#[tokio::test(start_paused = true)]
async fn kein_enter_in_eine_freigabe() {
    for (can, opens, lag, want, granted) in [
        (true, Opens::Never, 0, "abgeschickt", 0),
        (true, Opens::Before, 0, "remote.errAsks", 0),
        (true, Opens::Between, 0, "eingefügt", 0),
        // Der PC sieht die Frage selbst: Was das Handy davon weiß, spielt keine Rolle
        (true, Opens::Before, 60_000, "remote.errAsks", 0),
        (true, Opens::Between, 60_000, "eingefügt", 0),
        (false, Opens::Never, 0, "abgeschickt", 0),
        (false, Opens::Before, 0, "remote.errAsks", 0),
        (false, Opens::Between, 0, "eingefügt", 0),
        (false, Opens::Between, 400, "eingefügt", 0),
        // Eine Werkbank bis 1.1.x, deren Meldung hängt: Das Handy kann es nicht wissen, das Enter erteilt die Freigabe. Diese Lücke schließt nur die neue Werkbank
        (false, Opens::Between, 60_000, "abgeschickt", 1),
    ] {
        let what = format!("Werkbank prüft {can}, Freigabe {opens:?}, Meldung nach {lag} ms");
        let pc = Pc::new(can, opens, lag, Cuts::Never);
        let (peer, desk) = meet(&pc).await;
        let r = peer.submit("t", "eins\r\nzwei\x1b[201~\r1").await;
        assert_eq!((said(&r), pc.granted.load(Relaxed)), (want, granted), "{what}");
        let text = "eins\nzwei[201~\n1";
        let (pastes, enters) = (usize::from(want != "remote.errAsks"), usize::from(want == "abgeschickt"));
        assert_eq!((pc.count(text), pc.count("\r"), pc.all().len()), (pastes, enters, pastes + enters), "{what}: {:?}", pc.all());
        if pastes == 1 && !can { assert_eq!(pc.all()[0], format!("\x1b[200~{text}\x1b[201~")); }
        // Später kommt nichts nach, und gemeldet wird nur über das Ergebnis
        sleep(Duration::from_secs(30)).await;
        assert_eq!((pc.all().len(), desk.unsent.lock().unwrap().len()), (pastes + enters, 0), "{what}");
        peer.close();
    }
}

/// Reißt die Leitung mittendrin, läuft der Auftrag nie ein zweites Mal, auch das Enter kommt nicht nach. Was dabei herauskam, ist ehrlich benannt
#[tokio::test(start_paused = true)]
async fn abriss_wiederholt_keinen_auftrag() {
    for (can, cuts, want, enters) in [
        // Der PC führt zu Ende, was er angefangen hat; das Handy weiß es nur nicht
        (true, Cuts::Pasted, "remote.errLost", 1),
        (true, Cuts::Entered, "remote.errLost", 1),
        (false, Cuts::Pasted, "remote.errLost", 0),
        (false, Cuts::Acked, "eingefügt", 0),
        (false, Cuts::Entered, "remote.errLost", 1),
    ] {
        let what = format!("Werkbank prüft {can}, Abriss {cuts:?}");
        let pc = Pc::new(can, Opens::Never, 0, cuts);
        let (peer, desk) = meet(&pc).await;
        assert_eq!(said(&peer.submit("t", "bau").await), want, "{what}");
        sleep(Duration::from_millis(400)).await;
        back(&peer).await;
        sleep(Duration::from_secs(60)).await;
        assert!(peer.connected() && pc.dials.load(Relaxed) == 2, "{what}: {} Anwahlen", pc.dials.load(Relaxed));
        assert_eq!((pc.count("bau"), pc.count("\r"), desk.unsent.lock().unwrap().len()), (1, enters, 0), "{what}");
        // Danach geht es ganz normal weiter
        assert_eq!(said(&peer.submit("t", "und weiter").await), "abgeschickt", "{what}");
        assert_eq!((pc.count("und weiter"), pc.count("\r")), (1, enters + 1), "{what}");
        peer.close();
    }
}

/// Fehlt die Leitung gerade, wartet der Auftrag kurz. Danach, nach dem Schlaf oder wenn ihn jemand aufgibt, geht nichts mehr hinaus
#[tokio::test(start_paused = true)]
async fn auftrag_wartet_und_verfaellt() {
    for can in [true, false] {
        let pc = Pc::new(can, Opens::Never, 0, Cuts::Never);
        let (peer, _) = meet(&pc).await;
        let away = |on: bool| { peer.pause(on); if !on { peer.there(There::Yes); } };
        // weg, und gleich wieder da
        pc.line.lock().unwrap().cancel();
        sleep(Duration::from_millis(1)).await;
        assert_eq!((peer.connected(), said(&peer.submit("t", "kurz").await)), (false, "abgeschickt"), "{can}");
        // aufgegeben, solange er wartet
        pc.line.lock().unwrap().cancel();
        sleep(Duration::from_millis(1)).await;
        assert!(timeout(Duration::from_millis(1), peer.submit("t", "aufgegeben")).await.is_err());
        back(&peer).await;
        // geschlafen, bevor er hinausging
        pc.line.lock().unwrap().cancel();
        sleep(Duration::from_millis(1)).await;
        let p = peer.clone();
        let slept = tokio::spawn(async move { p.submit("t", "verschlafen").await });
        sleep(Duration::from_millis(1)).await;
        SLEPT.set(SLEPT.get() + 3_600_000);
        assert_eq!(said(&slept.await.unwrap()), "remote.errOffline", "{can}");
        // angehalten
        away(true);
        sleep(Duration::from_secs(1)).await;
        assert_eq!(said(&peer.submit("t", "angehalten").await), "remote.errOffline", "{can}");
        away(false);
        back(&peer).await;
        // zu lang
        assert_eq!(said(&peer.submit("t", &"x".repeat(2_000_001)).await), "remote.errFailed", "{can}");
        sleep(Duration::from_secs(60)).await;
        assert_eq!((pc.count("kurz"), pc.count("\r"), pc.all().len()), (1, 1, 2), "{can}: {:?}", pc.all());
        peer.close();
    }
}

/// Die Leitung gilt noch als da, und bevor der Auftrag hinausgeht, ist sie weg. Dann ging nachweislich nichts hinaus: Er nimmt die nächste, statt „nicht verbunden“ zu melden
#[tokio::test(start_paused = true)]
async fn leitung_weg_vor_dem_absenden() {
    for (can, torn) in [(true, true), (false, true), (true, false)] {
        let what = format!("Werkbank prüft {can}, abgerissen {torn}");
        let pc = Pc::new(can, Opens::Never, 0, Cuts::Never);
        let (peer, desk) = meet(&pc).await;
        let p = peer.clone();
        let job = if torn {
            // Alles auf einem Faden, der Reihe nach: Der PC lässt die Leitung fallen, dann prüft der Auftrag sie, dann erst merkt es diese Seite, und dann will er hinaus
            pc.line.lock().unwrap().cancel();
            tokio::spawn(async move { assert!(p.standing(), "gilt noch als da"); p.submit("t", "bau").await })
        } else {
            // Der PC legt ordentlich auf: Alles Laufende geht weiter, die Leitung steht also, aber Neues nimmt er nicht mehr an
            pc.closes.notify_one();
            sleep(Duration::from_secs(1)).await;
            tokio::spawn(async move { assert!(p.standing(), "gilt noch als da"); p.submit("t", "bau").await })
        };
        assert_eq!(said(&job.await.unwrap()), "abgeschickt", "{what}");
        sleep(Duration::from_secs(60)).await;
        assert_eq!((pc.count("bau"), pc.count("\r"), pc.dials.load(Relaxed), desk.unsent.lock().unwrap().len()), (1, 1, 2, 0), "{what}");
        assert_eq!(said(&peer.submit("t", "weiter").await), "abgeschickt", "{what}");
        peer.close();
    }
}

/// Vorher Getipptes kommt auf einem anderen Strom. Der Auftrag wartet, bis es drüben ist, und zwei Aufträge zugleich mischen sich nicht. Leer heißt nur Enter, aber geprüft
#[tokio::test(start_paused = true)]
async fn auftraege_der_reihe_nach() {
    for can in [true, false] {
        let pc = Pc::new(can, Opens::Never, 0, Cuts::Never);
        let (peer, _) = meet(&pc).await;
        pc.deaf.send_replace(true);
        drop(peer.write("t", "vorher"));
        let since = Instant::now();
        let (a, b) = (peer.clone(), peer.clone());
        let one = tokio::spawn(async move { a.submit("t", "A").await });
        sleep(Duration::from_millis(1)).await;
        let two = tokio::spawn(async move { b.submit("t", "B").await });
        sleep(Duration::from_millis(1500)).await;
        assert_eq!(pc.all().len(), 1, "{can}: ohne Quittung geht der Auftrag nicht hinaus");
        pc.deaf.send_replace(false);
        assert_eq!((said(&one.await.unwrap()), said(&two.await.unwrap())), ("abgeschickt", "abgeschickt"), "{can} nach {:?}", since.elapsed());
        assert_eq!(said(&peer.submit("t", "").await), "abgeschickt");
        let typed: Vec<_> = pc.all().iter().map(|x| x.replace("\x1b[200~", "").replace("\x1b[201~", "")).collect();
        assert_eq!(typed, ["vorher", "A", "\r", "B", "\r", "\r"], "{can}");
        // Bleibt die Quittung ganz aus, überholt er das Getippte auch nach der Frist nicht
        pc.deaf.send_replace(true);
        drop(peer.write("t", "hängt"));
        assert_eq!((said(&peer.submit("t", "C").await), pc.count("C")), ("remote.errOffline", 0), "{can}");
        pc.deaf.send_replace(false);
        sleep(Duration::from_secs(1)).await;
        pc.ask();
        sleep(Duration::from_millis(100)).await;
        assert_eq!((said(&peer.submit("t", "").await), pc.granted.load(Relaxed)), ("remote.errAsks", 0), "{can}: auch ein Enter allein bestätigt nichts");
        peer.close();
    }
}

/// Was drüben niemand vorgesehen hat, gilt nie als abgeschickt. Und was drüben war, geht kein zweites Mal hinaus, auch wenn die Antwort so klingt, als wäre es nie hinausgegangen
#[tokio::test(start_paused = true)]
async fn unbekannte_antwort_gilt_nicht_als_abgeschickt() {
    for (status, reply, want) in [
        (200, "{\"v\":\"later\"}", "eingefügt"), (200, "{\"v\":1}", "eingefügt"), (200, "{}", "eingefügt"), (200, "Unsinn", "remote.errLost"), (200, "", "remote.errLost"),
        (503, "{\"e\":{\"k\":\"remote.errOffline\",\"p\":{\"name\":\"Fern\"}}}", "remote.errOffline"),
    ] {
        let desk = Arc::new(Odd(status, reply, Arc::default()));
        let peer = Peer::new(&tokio::runtime::Handle::current(), desk.clone(), Default::default(), None, 0);
        peer.there(There::Yes);
        back(&peer).await;
        assert_eq!(said(&peer.submit("t", "x").await), want, "{reply}");
        sleep(Duration::from_secs(60)).await;
        assert_eq!((desk.2.load(Relaxed), peer.connected()), (1, true), "{reply}");
        peer.close();
    }
}
struct Odd(u16, &'static str, /** Aufträge, die ankamen */ Arc<AtomicUsize>);
impl Odd {
    async fn serve(io: DuplexStream, status: u16, reply: &'static str, came: Arc<AtomicUsize>) -> std::result::Result<(), Torn> {
        let pc = Pc::new(true, Opens::Never, 0, Cuts::Never);
        let mut c = h2::server::handshake(io).await?;
        while let Some(Ok((r, mut s))) = c.accept().await {
            if r.uri().path() != "/ruf/submit" { tokio::spawn(pc.clone().answer(r, s)); continue; }
            came.fetch_add(1, Relaxed);
            push(&mut s.send_response(Response::builder().status(status).body(()).unwrap(), false)?, reply.into(), true).await?;
        }
        Ok(())
    }
}
impl Owner for Odd {
    fn dial(&self) -> Later<std::result::Result<Wire, DialError>> { let (status, reply, came) = (self.0, self.1, self.2.clone()); Box::pin(async move { let (near, far) = tokio::io::duplex(1 << 20); tokio::spawn(Self::serve(far, status, reply, came)); Ok(Wire { io: Box::new(near), route: None }) }) }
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
