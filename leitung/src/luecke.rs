//! Was in einer Lücke geschieht: Der PC startet neu, ein Terminal verschwindet oder kommt wieder, eine Freigabe wird kleiner. Nichts davon bleibt still, und nichts Zustellbares geht verloren.
//! Gegen eine Werkbank bis 1.1.x, die Abgelehntes still schluckt, und eine neue, die es in der Quittung nennt.
use std::{collections::BTreeMap, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed}}, time::Duration};

use bytes::Bytes;
use h2::{RecvStream, server::SendResponse};
use http::{Request, Response, StatusCode};
use serde_json::{Value, json};
use tokio::{io::DuplexStream, sync::watch, time::{sleep, timeout}};
use tokio_util::sync::CancellationToken;

use crate::{client::*, hub::TermSink, msg::{Fail, Msg, Result}, sim::{input, until}, state::{TermExit, TermInfo}, tls::TunnelError, wire::{Lines, Torn, Wire, push}};

/// Der PC. Was sich an ihm ändert, erfährt die Leitung über `news`
struct Pc {
    /// Nennt Abgelehntes in der Quittung
    tells: bool,
    /// Die Terminals und was sie gedruckt haben; None = zu Ende
    ptys: Mutex<BTreeMap<String, Option<String>>>,
    /// Freigegeben, und darf man tippen?
    share: Mutex<(bool, bool)>,
    typed: Mutex<Vec<String>>,
    run: Mutex<(String, u64)>,
    news: watch::Sender<u64>,
    /// Zeilen für den Dauerstrom, die kein Stand sind
    lines: tokio::sync::broadcast::Sender<String>,
    line: Mutex<CancellationToken>,
    closed: AtomicBool,
    /// Quittungen bleiben aus
    mute: AtomicBool,
    /// Solange das gilt, bleibt auf einer neuen Leitung schon die erste aus
    hold: watch::Sender<bool>,
    /// Kopf `x-ab` je Anhängen, '' ohne
    from: Mutex<Vec<String>>,
    /// Marke der Frage, die am PC gerade offen ist
    mark: Mutex<String>,
    /// So oft wurde nach allen Terminals gefragt; so oft geht es noch schief; so lange dauert die Antwort
    asked: AtomicUsize, broken: AtomicUsize, slow: AtomicU64,
}
impl Pc {
    fn new(tells: bool) -> Arc<Self> {
        Arc::new(Self {
            tells, ptys: Mutex::new([("t".to_owned(), Some("Prompt> ".to_owned()))].into()), share: Mutex::new((true, true)), typed: Mutex::default(), run: Mutex::default(), news: watch::Sender::new(0), lines: tokio::sync::broadcast::channel(100).0,
            line: Mutex::default(), closed: AtomicBool::new(false), mute: AtomicBool::new(false), hold: watch::Sender::new(false), from: Mutex::default(), mark: Mutex::default(), asked: AtomicUsize::new(0), broken: AtomicUsize::new(0), slow: AtomicU64::new(0),
        })
    }
    fn change(&self) { self.news.send_modify(|n| *n += 1); }
    fn asks(&self, mark: &str) { *self.mark.lock().unwrap() = mark.to_owned(); self.change(); }
    fn cut(&self) { self.line.lock().unwrap().cancel(); }
    fn print(&self, id: &str, x: &str) { if let Some(Some(t)) = self.ptys.lock().unwrap().get_mut(id) { t.push_str(x); } self.change(); }
    fn share(&self, on: bool, work: bool) { *self.share.lock().unwrap() = (on, work); let _ = self.lines.send(json!({ "t": "freigabe", "x": self.granted() }).to_string()); self.change(); }
    /// Beendet und neu gestartet: Von den Eingaben weiß er nichts mehr, und die Terminals von vorher gibt es nicht mehr
    fn reboot(&self) { self.cut(); *self.run.lock().unwrap() = Default::default(); self.ptys.lock().unwrap().clear(); self.change(); }
    fn granted(&self) -> Value { let (on, work) = *self.share.lock().unwrap(); json!({ "projects": if on { "alle" } else { "keine" }, "level": if work { "arbeiten" } else { "lesen" } }) }
    /// Zu haben ist, was freigegeben ist und (noch) da
    fn has(&self, id: &str) -> bool { self.share.lock().unwrap().0 && self.ptys.lock().unwrap().contains_key(id) }
    fn info(id: &str, exited: bool) -> Value { json!({ "id": id, "kind": "shell", "sessionId": "", "projectId": "p", "name": id, "icon": "", "exited": exited }) }
    fn typed(&self) -> String { self.typed.lock().unwrap().concat() }

    async fn serve(self: Arc<Self>, io: DuplexStream, line: CancellationToken) {
        let Ok(mut c) = h2::server::handshake(io).await else { return };
        let work = async { while let Some(Ok((r, s))) = c.accept().await { tokio::spawn(line.clone().run_until_cancelled_owned(self.clone().answer(r, s))); } };
        line.run_until_cancelled(work).await;
    }
    async fn answer(self: Arc<Self>, r: Request<RecvStream>, mut s: SendResponse<Bytes>) -> std::result::Result<(), Torn> {
        let path = r.uri().path().to_owned();
        let ok = || Response::new(());
        let not = |status| Response::builder().status(status).body(()).unwrap();
        match &*path {
            "/hallo" => {
                let mut hello = json!({ "name": "Fern", "version": "1", "protocol": 1, "granted": self.granted() });
                if self.tells { hello["can"] = json!(["submit"]); }
                push(&mut s.send_response(ok(), false)?, hello.to_string().into(), true).await
            }
            "/stand" => {
                let (mut tx, mut news, mut lines) = (s.send_response(ok(), false)?, self.news.subscribe(), self.lines.subscribe());
                loop {
                    news.borrow_and_update();
                    let (there, gone): (Vec<_>, Vec<_>) = ["t", "u", "v", "w"].into_iter().partition(|id| self.has(id) && self.ptys.lock().unwrap()[*id].is_some());
                    let (set, del) = (there.iter().map(|id| json!({ "id": format!("s-{id}"), "projectId": "p", "title": "S", "ptyId": id })).collect::<Vec<_>>(), gone.iter().map(|id| format!("s-{id}")).collect::<Vec<_>>());
                    push(&mut tx, (json!({ "t": "stand", "x": { "projects": { "set": [{ "id": "p", "name": "P", "root": "C:\\p" }] }, "sessions": { "set": set, "del": del } } }).to_string() + "\n").into(), false).await?;
                    loop { tokio::select! { biased; l = lines.recv() => push(&mut tx, (l.map_err(|_| Torn)? + "\n").into(), false).await?, r = news.changed() => { r.map_err(|_| Torn)?; break; } } }
                }
            }
            "/eingabe" => {
                let run = r.headers()["x-lauf"].to_str().unwrap().to_owned();
                let mut tx = s.send_response(ok(), false)?;
                let last = { let mut w = self.run.lock().unwrap(); if w.0 != run { *w = (run, 0); } w.1 };
                let _ = self.hold.subscribe().wait_for(|h| !h).await;
                push(&mut tx, format!("{{\"a\":{last}}}\n").into(), false).await?;
                let mut lines = Lines::new(Response::new(r.into_body()), 5_000_000);
                while let Some(l) = lines.next().await {
                    let ((n, method, args), seen) = (input(&l), serde_json::from_slice::<Value>(&l).unwrap().get(3).cloned().unwrap_or_default());
                    { let mut w = self.run.lock().unwrap(); if n <= w.1 { continue; } w.1 = n; }
                    let good = method == "viewing" || (self.has(args[0].as_str().unwrap()) && self.share.lock().unwrap().1);
                    let other = self.tells && seen["once"] == true && seen["q"] != **self.mark.lock().unwrap();
                    if good && !other && method == "write" { self.typed.lock().unwrap().push(args[1].as_str().unwrap().to_owned()); }
                    if self.mute.load(Relaxed) { continue; }
                    let no = if self.tells && !good && method == "write" { format!(",\"no\":[{n}]") } else if other { format!(",\"q\":[{n}]") } else { String::new() };
                    push(&mut tx, format!("{{\"a\":{n}{no}}}\n").into(), false).await?;
                }
                Ok(())
            }
            "/ruf/terms" => {
                self.asked.fetch_add(1, Relaxed);
                let (list, on) = (self.ptys.lock().unwrap().iter().map(|(id, t)| Self::info(id, t.is_none())).collect::<Vec<_>>(), self.share.lock().unwrap().0);
                sleep(Duration::from_millis(self.slow.load(Relaxed))).await;
                if self.broken.try_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok() { s.send_response(not(StatusCode::INTERNAL_SERVER_ERROR), true)?; return Ok(()); }
                if !on { s.send_response(not(StatusCode::FORBIDDEN), true)?; return Ok(()); }
                push(&mut s.send_response(ok(), false)?, json!({ "v": list }).to_string().into(), true).await
            }
            _ => {
                let Some(id) = path.strip_prefix("/terminal/").map(str::to_owned) else { return std::future::pending().await };
                let from = r.headers().get("x-ab").map(|v| v.to_str().unwrap().to_owned());
                self.from.lock().unwrap().push(from.clone().unwrap_or_default());
                if !self.has(&id) { s.send_response(not(StatusCode::NOT_FOUND), true)?; return Ok(()); }
                let mut at = from.and_then(|f| f.strip_prefix("feed-1:").map(|n| n.parse::<usize>().unwrap()));
                let (mut tx, mut news, mut told, mut mark) = (s.send_response(ok(), false)?, self.news.subscribe(), false, at.is_none().then(String::new));
                push(&mut tx, (json!({ if at.is_some() { "w" } else { "n" }: "feed-1" }).to_string() + "\n").into(), false).await?;
                loop {
                    news.borrow_and_update();
                    if !self.has(&id) { return Ok(()); }
                    let all = self.ptys.lock().unwrap()[&id].clone();
                    let Some(all) = all else { return push(&mut tx, "{\"e\":3}\n".into(), true).await };
                    let (all, from) = (all.encode_utf16().collect::<Vec<_>>(), at.unwrap_or(0));
                    assert!(from <= all.len(), "mehr gezählt, als es gab");
                    if !std::mem::replace(&mut told, true) { push(&mut tx, format!("{{\"v\":{}}}\n", all.len()).into(), false).await?; }
                    if from < all.len() { push(&mut tx, (json!({ "d": String::from_utf16(&all[from..]).unwrap() }).to_string() + "\n").into(), false).await?; }
                    at = Some(all.len());
                    let now = self.mark.lock().unwrap().clone();
                    if self.tells && mark.as_ref() != Some(&now) { push(&mut tx, (json!({ "q": now }).to_string() + "\n").into(), false).await?; mark = Some(now); }
                    news.changed().await.map_err(|_| Torn)?;
                }
            }
        }
    }
}

/// Dieses Gerät: Was es meldet, der Reihe nach
#[derive(Default)]
struct Told { unsent: Mutex<Vec<(String, String, u64, String)>>, exits: Mutex<Vec<(String, i64)>>, lists: Mutex<Vec<Vec<(String, bool)>>> }
impl Told {
    fn text(&self) -> String { self.unsent.lock().unwrap().iter().map(|u| &*u.1).collect() }
    fn why(&self) -> Vec<String> { let mut all: Vec<_> = self.unsent.lock().unwrap().iter().map(|u| u.3.clone()).collect(); all.dedup(); all }
    fn list(&self) -> Vec<(String, bool)> { self.lists.lock().unwrap().last().cloned().unwrap_or_default() }
}
struct Desk(Arc<Pc>, Arc<Told>);
impl Owner for Desk {
    fn dial(&self) -> Later<std::result::Result<Wire, DialError>> {
        let pc = self.0.clone();
        Box::pin(async move {
            sleep(Duration::from_millis(50)).await;
            // Der Weg dorthin ist zu. Ohne eigene Anmeldung (NoLogin) wartete sie bis zu einer Minute, und in der Lücke Getipptes wäre allein vom Warten verfallen
            if pc.closed.load(Relaxed) { return Err(DialError::Tunnel(TunnelError::Gone)); }
            let ((near, far), line) = (tokio::io::duplex(1 << 20), CancellationToken::new());
            *pc.line.lock().unwrap() = line.clone();
            tokio::spawn(pc.serve(far, line));
            Ok(Wire { io: Box::new(near), route: None })
        })
    }
    fn name(&self) -> String { "Fern".into() }
    fn change(&self) {}
    fn hello(&self, _name: &str, _version: &str, _system: Option<&str>) {}
    fn term(&self, t: TermInfo) { let mut l = self.1.list(); l.retain(|x| x.0 != t.id); l.push((t.id, t.exited)); self.1.lists.lock().unwrap().push(l); }
    fn terms(&self, all: Vec<TermInfo>) { self.1.lists.lock().unwrap().push(all.into_iter().map(|t| (t.id, t.exited)).collect()); }
    fn exit(&self, e: TermExit) { self.1.exits.lock().unwrap().push((e.pty_id, e.code)); }
    fn failed(&self, _e: DialError) {}
    fn forgotten(&self) {}
    fn unsent(&self, lost: Vec<(String, String, u64)>, why: Msg) { self.1.unsent.lock().unwrap().extend(lost.into_iter().map(|(p, t, n)| (p, t, n, why.key().to_owned()))); }
    fn wanted(&self) {}
    fn doubt(&self) {}
}
/// Eine Anzeige. `hidden` = so viel vom Ende bekam die App noch nicht; None = nicht einmal den letzten Neuanfang
#[derive(Default)]
struct Glass { text: Mutex<String>, said: Mutex<Vec<String>>, hidden: Mutex<Option<u64>>, asked: AtomicUsize }
impl Glass {
    fn new() -> Arc<Self> { Arc::new(Self { hidden: Mutex::new(Some(0)), ..Self::default() }) }
    fn text(&self) -> String { self.text.lock().unwrap().clone() }
    fn said(&self) -> Vec<String> { self.said.lock().unwrap().clone() }
    fn say(&self, x: &str) { assert_eq!(self.asked.load(Relaxed), 0, "nach dem letzten Aufruf noch {x}"); self.said.lock().unwrap().push(x.into()); }
}
impl TermSink for Glass {
    fn reset(&self) { self.say("neu"); self.text.lock().unwrap().clear(); }
    fn resumed(&self) { self.say("weiter"); }
    fn data(&self, t: &str) { self.text.lock().unwrap().push_str(t); }
    fn size(&self, _c: u16, _r: u16, _mine: bool, _by: &str) {}
    fn caught_up(&self) { self.say("da"); }
    fn away(&self) { self.say("weg"); }
    fn ended(&self, code: i64) { self.say(&format!("Ende {code}")); }
    fn unseen(&self) -> Option<u64> { assert_eq!(self.asked.fetch_add(1, Relaxed), 0, "einmal gefragt"); *self.hidden.lock().unwrap() }
}
async fn meet(pc: &Arc<Pc>) -> (Arc<Peer>, Arc<Told>) {
    let told = Arc::new(Told::default());
    let peer = Peer::new(&tokio::runtime::Handle::current(), Arc::new(Desk(pc.clone(), told.clone())), Default::default(), None, 0);
    peer.there(There::Yes);
    until("verbunden", || peer.connected()).await;
    (peer, told)
}
async fn wait(ms: u64) { sleep(Duration::from_millis(ms)).await; }
type Said = tokio::sync::oneshot::Receiver<Result<()>>;
/// Welche Meldung zu dieser Eingabe kam, '' = angekommen
async fn why(r: Said) -> String { r.await.expect("jede Quittung kommt").err().map(|e| e.msg.key().to_owned()).unwrap_or_default() }

/// Der PC startet binnen Sekunden neu, und in der Lücke wird getippt. Das Terminal gibt es nicht mehr: Es kommt nicht an, aber wer tippte, erfährt es
#[tokio::test(start_paused = true)]
async fn getipptes_ueber_einen_neustart() {
    for (tells, before) in [(false, false), (false, true), (true, false), (true, true)] {
        let pc = Pc::new(tells);
        let (peer, told) = meet(&pc).await;
        assert_eq!(why(peer.write("t", "alt ")).await, "");
        // Mit `before` kam noch etwas an, aber die Quittung nicht mehr zurück: Ob es ankam, weiß hier niemand
        pc.mute.store(true, Relaxed);
        let open = before.then(|| peer.write("t", "vor "));
        wait(200).await;
        pc.mute.store(false, Relaxed);
        pc.closed.store(true, Relaxed);
        pc.reboot();
        wait(1000).await;
        let (a, b) = (peer.write("t", "rm -rf x"), peer.write("t", "\r"));
        wait(1500).await;
        pc.closed.store(false, Relaxed);
        until("wieder verbunden", || peer.connected()).await;
        let want = if tells { "remote.errRefused" } else { "remote.errLost" };
        if let Some(o) = open { assert_eq!(why(o).await, "remote.errLost"); }
        assert_eq!((why(a).await, why(b).await), (want.into(), want.into()), "tells {tells}");
        wait(1000).await;
        let mut reasons = vec![want.to_owned()];
        if before && tells { reasons.insert(0, "remote.errLost".into()); }
        assert_eq!((told.text(), told.why()), (format!("{}rm -rf x\r", if before { "vor " } else { "" }), reasons), "tells {tells}");
        assert_eq!(pc.typed(), if before { "alt vor " } else { "alt " });
        // Danach geht es weiter wie immer
        pc.ptys.lock().unwrap().insert("u".into(), Some(String::new()));
        pc.change();
        assert_eq!(why(peer.write("u", "neu")).await, "");
        assert!(pc.typed().ends_with(" neu"));
        peer.close();
    }
}
/// Nach einer Minute ohne Leitung vergisst der PC die Eingaben von sich aus und lief doch weiter. Wer sein Handy nach zwei Minuten aus der Tasche nimmt und gleich tippt, dessen Text ist zustellbar und kommt an:
/// Die Zeitgeber standen im Schlaf, und für sie riss die Leitung eben erst
#[tokio::test(start_paused = true)]
async fn vergessen_ist_kein_neustart() {
    for tells in [false, true] {
        let pc = Pc::new(tells);
        let (peer, told) = meet(&pc).await;
        assert_eq!(why(peer.write("t", "alt ")).await, "");
        pc.closed.store(true, Relaxed);
        pc.cut();
        wait(500).await;
        SLEPT.set(SLEPT.get() + 120_000);
        *pc.run.lock().unwrap() = Default::default();
        let r = peer.write("t", "frisch");
        wait(500).await;
        pc.closed.store(false, Relaxed);
        assert_eq!(why(r).await, "", "tells {tells}");
        assert_eq!((pc.typed(), told.text()), ("alt frisch".into(), String::new()));
        peer.close();
    }
}
/// In der Lücke wird aus „arbeiten“ ein „ansehen“: Der ganze Text kommt zurück, nicht nur das Enter danach
#[tokio::test(start_paused = true)]
async fn recht_wird_in_der_luecke_kleiner() {
    for tells in [false, true] {
        let pc = Pc::new(tells);
        let (peer, told) = meet(&pc).await;
        assert_eq!(why(peer.write("t", "alt ")).await, "");
        pc.closed.store(true, Relaxed);
        pc.cut();
        pc.share(true, false);
        wait(500).await;
        let (a, b) = (peer.write("t", "git push"), peer.write("t", "\r"));
        pc.closed.store(false, Relaxed);
        assert_eq!((why(a).await, why(b).await), ("remote.errRight".into(), "remote.errRight".into()), "tells {tells}");
        wait(1000).await;
        assert_eq!((told.text(), told.why(), pc.typed()), ("git push\r".into(), vec!["remote.errRight".to_owned()], "alt ".into()));
        peer.close();
    }
}
/// Bei stehender Leitung geht ein Terminal zu, dem hier niemand zusieht: Eine neue Werkbank lehnt das Getippte ab, und jede Quittung gilt nur ihrer Eingabe
#[tokio::test(start_paused = true)]
async fn abgelehntes_steht_in_der_quittung() {
    let pc = Pc::new(true);
    pc.ptys.lock().unwrap().insert("u".into(), Some(String::new()));
    let (peer, told) = meet(&pc).await;
    pc.ptys.lock().unwrap().remove("t");
    let all = [peer.write("u", "1"), peer.write("t", "a"), peer.write("u", "2"), peer.write("t", "b"), peer.write("u", "3")];
    let mut said = vec![];
    for r in all { said.push(why(r).await); }
    assert_eq!(said, ["", "remote.errRefused", "", "remote.errRefused", ""]);
    wait(1000).await;
    // Je Taste eine Absage, aber nur eine Meldung
    assert_eq!(*told.unsent.lock().unwrap(), [("t".to_owned(), "ab".to_owned(), 2, "remote.errRefused".to_owned())]);
    assert_eq!(pc.typed(), "123");
    peer.close();
}
/// Die Freigabe geht weg und kommt wieder. Das Terminal ist nicht beendet, nur nicht zu haben, und danach geht es von selbst weiter, ohne dass etwas fehlt
#[tokio::test(start_paused = true)]
async fn freigabe_weg_und_wieder_da() {
    for torn in [false, true] {
        let pc = Pc::new(false);
        let (peer, told) = meet(&pc).await;
        let glass = Glass::new();
        let stop = peer.attach("t", glass.clone(), false);
        until("Inhalt", || glass.text() == "Prompt> " && glass.said() == ["neu", "da"]).await;
        if torn { pc.closed.store(true, Relaxed); pc.cut(); }
        pc.share(false, true);
        wait(1000).await;
        pc.closed.store(false, Relaxed);
        until("weg", || glass.said() == ["neu", "da", "weg"]).await;
        let asked = pc.from.lock().unwrap().len();
        // Getipptes kommt sofort zurück, auch bei einer Werkbank, die es still schluckte
        assert_eq!(why(peer.write("t", "abc")).await, "remote.errRefused");
        assert_eq!(peer.submit("t", "abc").await.unwrap_err().msg.key(), "remote.errRefused");
        // Solange sich nichts ändert, wird nicht nachgefragt, und gemeldet wird es nur einmal
        wait(30_000).await;
        pc.print("t", "inzwischen ");
        wait(5000).await;
        assert_eq!((pc.from.lock().unwrap().len(), glass.said().len()), (asked, 3));
        pc.share(true, true);
        until("wieder da", || glass.text() == "Prompt> inzwischen " && glass.said() == ["neu", "da", "weg", "weiter", "da"]).await;
        assert_eq!(why(peer.write("t", "geht")).await, "");
        assert_eq!((pc.typed(), told.text(), told.why()), ("geht".into(), "abc".into(), vec!["remote.errRefused".to_owned()]));
        // Geht sie noch einmal weg, wird auch das gemeldet. Ein Ende war nie dabei
        pc.share(false, true);
        until("noch einmal weg", || glass.said().last().is_some_and(|x| x == "weg")).await;
        assert!(told.exits.lock().unwrap().is_empty());
        stop.cancel();
        peer.close();
    }
}
/// Zu Ende heißt es nur, wenn der PC es sagt, dann aber mit dem richtigen Code: auch, wenn er das Terminal inzwischen vergessen hat, und auch, wenn es gerade nicht zu haben war
#[tokio::test(start_paused = true)]
async fn ende_bleibt_ende() {
    let pc = Pc::new(true);
    let (peer, told) = meet(&pc).await;
    let glass = Glass::new();
    drop(peer.attach("t", glass.clone(), false));
    until("Inhalt", || glass.said() == ["neu", "da"]).await;
    pc.ptys.lock().unwrap().insert("t".into(), None);
    pc.change();
    until("Ende", || glass.said().last().is_some_and(|x| x == "Ende 3")).await;
    assert_eq!(why(peer.write("t", "x")).await, "remote.errRefused");
    until("gemeldet", || *told.exits.lock().unwrap() == [("t".to_owned(), 3)]).await;
    assert_eq!(why(peer.write("t", "y")).await, "remote.errRefused");
    pc.ptys.lock().unwrap().clear();
    pc.change();
    let again = Glass::new();
    drop(peer.attach("t", again.clone(), false));
    until("noch einmal Ende", || again.said() == ["Ende 3"]).await;
    // Eines, das gerade nicht zu haben ist, und dann kommt sein Ende über den Dauerstrom
    let third = Glass::new();
    drop(peer.attach("u", third.clone(), false));
    until("weg", || third.said() == ["weg"]).await;
    pc.lines.send(json!({ "t": "ende", "x": { "ptyId": "u", "sessionId": "", "code": 7, "early": false } }).to_string()).unwrap();
    until("doch zu Ende", || third.said() == ["weg", "Ende 7"]).await;
    until("jedes einmal", || *told.exits.lock().unwrap() == [("t".to_owned(), 3), ("u".to_owned(), 7)]).await;
    wait(5000).await;
    assert_eq!(told.exits.lock().unwrap().len(), 2);
    peer.close();
}
/// Wer abhängt und weitermacht, bekommt noch, was die App beim Abhängen nicht mehr sah
#[tokio::test(start_paused = true)]
async fn ungesehenes_kommt_beim_wiederkommen() {
    let pc = Pc::new(true);
    pc.print("t", "zwei🙂drei");
    let (peer, _told) = meet(&pc).await;
    // (nicht gesehen, was der Nächste noch bekommt)
    for (hidden, rest) in [(Some(0), ""), (Some(4), "drei"), (Some(6), "🙂drei"), (Some(10), "zwei🙂drei"), (None, "Prompt> zwei🙂drei"), (Some(999), "Prompt> zwei🙂drei")] {
        let first = Glass::new();
        *first.hidden.lock().unwrap() = hidden;
        let stop = peer.attach("t", first.clone(), false);
        until("Inhalt", || first.text() == "Prompt> zwei🙂drei" && first.said().last().is_some_and(|x| x == "da")).await;
        stop.cancel();
        let next = Glass::new();
        let stop = peer.attach("t", next.clone(), true);
        until("weiter", || next.said().last().is_some_and(|x| x == "da")).await;
        assert_eq!((next.text(), next.said()), (rest.to_owned(), vec![if hidden.is_none() { "neu".to_owned() } else { "weiter".into() }, "da".into()]), "{hidden:?}");
        assert_eq!(first.asked.load(Relaxed), 1);
        stop.cancel();
        until("losgelassen", || next.asked.load(Relaxed) == 1).await;
    }
    peer.close();
}
/// Welche Terminals es gibt: auf jeder Leitung ganz, nach jeder Änderung neu, und nie älter als das, was der Dauerstrom schon sagte
#[tokio::test(start_paused = true)]
async fn liste_der_terminals() {
    let of = |x: &[(&str, bool)]| x.iter().map(|(id, e)| ((*id).to_owned(), *e)).collect::<Vec<_>>();
    let pc = Pc::new(true);
    let (peer, told) = meet(&pc).await;
    until("erste Liste", || told.list() == of(&[("t", false)])).await;
    // Kurzer Abriss: Währenddessen geht eines auf und eines zu, und niemand meldet es
    pc.closed.store(true, Relaxed);
    pc.cut();
    { let mut p = pc.ptys.lock().unwrap(); p.clear(); p.insert("u".into(), Some(String::new())); }
    wait(1500).await;
    pc.closed.store(false, Relaxed);
    until("nach dem Abriss", || told.list() == of(&[("u", false)])).await;
    // Nichts freigegeben: Schon die Frage wird abgelehnt
    pc.share(false, true);
    until("nichts mehr", || told.list().is_empty()).await;
    pc.share(true, true);
    until("wieder da", || told.list() == of(&[("u", false)])).await;
    wait(2000).await;
    // Geht sie schief, kommt sie noch einmal
    let asked = pc.asked.load(Relaxed);
    pc.broken.store(2, Relaxed);
    pc.ptys.lock().unwrap().insert("v".into(), Some(String::new()));
    pc.change();
    until("trotz Fehlern", || told.list() == of(&[("u", false), ("v", false)])).await;
    assert_eq!(pc.asked.load(Relaxed), asked + 3);
    // Ändert sich nichts daran, fragt auch niemand
    for _ in 0..20 { pc.print("u", "x"); wait(500).await; }
    assert_eq!(pc.asked.load(Relaxed), asked + 3);
    // Während die Antwort unterwegs ist, geht eines auf und eines zu: Die Liste von vorher nimmt es nicht zurück
    pc.slow.store(3000, Relaxed);
    let lists = told.lists.lock().unwrap().len();
    pc.ptys.lock().unwrap().insert("w".into(), Some(String::new()));
    pc.change();
    until("gefragt", || pc.asked.load(Relaxed) == asked + 4).await;
    pc.lines.send(json!({ "t": "term", "x": Pc::info("z", false) }).to_string()).unwrap();
    pc.lines.send(json!({ "t": "ende", "x": { "ptyId": "u", "sessionId": "", "code": 0, "early": false } }).to_string()).unwrap();
    until("beide Meldungen und die Antwort", || told.lists.lock().unwrap().len() == lists + 2).await;
    assert_eq!(told.list(), of(&[("u", true), ("v", false), ("w", false), ("z", false)]));
    peer.close();
}
/// So viel Verlorenes wird gemeldet, mehr nicht: Gezählt wird alles, behalten höchstens ein Megabyte, auch wenn jedes Zeichen zwei Byte braucht
#[tokio::test(start_paused = true)]
async fn meldung_hat_eine_grenze() {
    let pc = Pc::new(true);
    let (peer, told) = meet(&pc).await;
    for text in ["ä".repeat(400_001), "ä".repeat(400_001), "ä".repeat(400_001), "ä".repeat(400_001), "x".into()] { drop(peer.miss("t", &text, Fail::new("remote.errRight"))); }
    wait(1000).await;
    let all = told.unsent.lock().unwrap().clone();
    assert_eq!(all.iter().map(|u| (&*u.0, u.1.len(), u.2, &*u.3)).collect::<Vec<_>>(), [("t", 1_000_000, 1_600_005, "remote.errRight")]);
    peer.close();
}

/// Antwortet auf das, was gerade zu sehen ist
async fn reply(peer: &Arc<Peer>, keys: &str) -> Result<tokio::time::Instant> { let seen = peer.asked("t"); peer.answer("t", keys, &seen).await }
fn end(r: Result<tokio::time::Instant>) -> String { r.err().map(|e| e.msg.key().to_owned()).unwrap_or_default() }
async fn seen(peer: &Arc<Peer>, pc: &Arc<Pc>, resume: bool) -> (Arc<Glass>, CancellationToken) {
    let glass = Glass::new();
    let stop = peer.attach("t", glass.clone(), resume);
    until("alles zu sehen", || glass.said().last().is_some_and(|x| x == "da") && peer.showing("t").is_some()).await;
    assert!(pc.has("t"));
    (glass, stop)
}
/// Eine Antwort gilt dem Bild, das auf dieser Leitung ganz zu sehen war, und keinem anderen. Abhängen ändert daran nichts, wieder anhängen schon
#[tokio::test(start_paused = true)]
async fn antwort_gilt_dem_jetzigen_bild() {
    for tells in [false, true] {
        let pc = Pc::new(tells);
        let (peer, told) = meet(&pc).await;
        assert_eq!(end(reply(&peer, "nie gesehen").await), "remote.errOffline");
        let (glass, stop) = seen(&peer, &pc, false).await;
        // Der Reihe nach hinter dem, was vorher getippt wurde, und eingereiht schon beim ersten Poll: Späteres überholt sie nicht
        drop(peer.write("t", "1"));
        let mut job = Box::pin(reply(&peer, "2"));
        assert!(timeout(Duration::ZERO, &mut job).await.is_err());
        assert_eq!(why(peer.write("t", "3")).await, "");
        // Der Augenblick ist der, in dem die Quittung kam, nicht der, in dem jemand danach sieht
        wait(5000).await;
        assert!(job.await.unwrap().elapsed() >= Duration::from_millis(4900));
        stop.cancel();
        wait(1000).await;
        assert_eq!((end(reply(&peer, "4").await), pc.typed()), (String::new(), "1234".into()), "abgehängt, das Bild war das letzte");
        // Der Nächste sieht erst hin
        let next = Glass::new();
        peer.attach("t", next.clone(), true);
        assert_eq!(end(reply(&peer, "zu früh").await), "remote.errOffline");
        until("alles zu sehen", || next.said().last().is_some_and(|x| x == "da") && peer.showing("t").is_some()).await;
        assert_eq!(end(reply(&peer, "5").await), "");
        // Neue Leitung: Bis sie das Bild gebracht hat, ist auf dem Schirm noch das alte
        pc.cut();
        until("abgerissen", || !peer.connected()).await;
        assert_eq!(end(reply(&peer, "keine Leitung").await), "remote.errOffline");
        let before = next.said().len();
        until("wieder verbunden", || peer.connected()).await;
        assert_eq!((next.said().len(), end(reply(&peer, "altes Bild").await)), (before, "remote.errOffline".into()));
        until("wieder alles zu sehen", || next.said().len() == before + 2 && peer.showing("t").is_some()).await;
        assert_eq!(end(reply(&peer, "6").await), "");
        wait(30_000).await;
        assert_eq!((pc.typed(), told.text(), glass.asked.load(Relaxed)), ("123456".into(), String::new(), 1));
        peer.close();
    }
}
/// Reißt die Leitung, geht die Antwort nie ein zweites Mal hinaus, und das Ergebnis sagt, ob sie angekommen sein kann
#[tokio::test(start_paused = true)]
async fn antwort_ueberlebt_keinen_abriss() {
    for (sent, want, typed) in [(true, "remote.errLost", "1"), (false, "remote.errOffline", "")] {
        let pc = Pc::new(true);
        let (peer, told) = meet(&pc).await;
        let (_glass, _stop) = seen(&peer, &pc, false).await;
        let p = peer.clone();
        pc.mute.store(true, Relaxed);
        // Ohne `sent` der Reihe nach auf einem Faden: Der PC lässt die Leitung fallen, die Antwort wird eingereiht, und erst dann merkt es diese Seite
        if !sent { pc.cut(); }
        let job = tokio::spawn(async move { reply(&p, "1").await });
        if sent { until("angekommen", || pc.typed() == "1").await; pc.cut(); }
        assert_eq!(end(job.await.unwrap()), want);
        pc.mute.store(false, Relaxed);
        wait(60_000).await;
        assert!(peer.connected());
        assert_eq!((pc.typed(), told.text()), (typed.to_owned(), String::new()));
        peer.close();
    }
}
/// Zwei Geräte an einer Frage: Wer später kommt, trifft nicht die nächste. Auch nicht, wenn die Leitung dazwischen reißt
#[tokio::test(start_paused = true)]
async fn antwort_gilt_der_gesehenen_frage() {
    let pc = Pc::new(true);
    let (peer, told) = meet(&pc).await;
    pc.asks("frage-1");
    let (_glass, _stop) = seen(&peer, &pc, false).await;
    until("Marke da", || peer.asked("t") == "frage-1").await;
    // Am PC hat schon jemand geantwortet, und dort steht die zweite Frage. Hier weiß das noch niemand
    let was = peer.asked("t");
    pc.asks("frage-2");
    until("die nächste ist zu sehen", || peer.asked("t") == "frage-2").await;
    assert_eq!((end(peer.answer("t", "1", &was).await), pc.typed()), ("remote.errAsked".into(), String::new()));
    assert_eq!((end(reply(&peer, "2").await), pc.typed()), (String::new(), "2".into()));
    pc.cut();
    until("abgerissen", || !peer.connected()).await;
    assert_eq!(peer.asked("t"), "frage-2", "das alte Bild steht noch da");
    pc.asks("");
    until("wieder zu sehen, es fragt nichts mehr", || peer.showing("t").is_some() && peer.asked("t").is_empty()).await;
    assert_eq!(end(peer.answer("t", "3", "frage-2").await), "remote.errAsked");
    wait(1000).await;
    assert_eq!((pc.typed(), told.text()), ("2".into(), String::new()));
    peer.close();
}
/// Abgelehnt, nur ansehen, zu Ende: Es steht im Ergebnis und sonst nirgends
#[tokio::test(start_paused = true)]
async fn antwort_abgelehnt() {
    let pc = Pc::new(true);
    let (peer, told) = meet(&pc).await;
    let (glass, _stop) = seen(&peer, &pc, false).await;
    // Unbemerkt zu Ende: Das weiß nur der PC
    let was = pc.ptys.lock().unwrap().remove("t").unwrap();
    assert_eq!(end(reply(&peer, "1").await), "remote.errRefused");
    pc.ptys.lock().unwrap().insert("t".into(), was);
    assert_eq!(end(reply(&peer, "2").await), "");
    let sent = pc.run.lock().unwrap().1;
    pc.share(true, false);
    until("nur ansehen", || peer.granted().is_some_and(|g| g.level == crate::state::Level::View)).await;
    assert_eq!(end(reply(&peer, "3").await), "remote.errRight");
    pc.share(false, true);
    until("weg", || glass.said().last().is_some_and(|x| x == "weg")).await;
    assert_eq!(end(reply(&peer, "4").await), "remote.errRefused");
    wait(1000).await;
    assert_eq!((pc.run.lock().unwrap().1, pc.typed(), told.text()), (sent, "2".into(), String::new()), "die letzten beiden gingen gar nicht hinaus");
    peer.close();
}
/// Der Pfeil hinunter ging verloren, also darf das Enter danach nicht allein hinaus. Und was zu lange lag oder niemand mehr will, auch nicht
#[tokio::test(start_paused = true)]
async fn antwort_geht_nicht_allein_und_nicht_zu_spaet() {
    for (tells, before) in [(false, false), (true, true)] {
        let pc = Pc::new(tells);
        let (peer, told) = meet(&pc).await;
        assert_eq!(why(peer.write("t", "alt ")).await, "");
        let (glass, _stop) = seen(&peer, &pc, false).await;
        // Neu gestartet, und das Terminal gibt es gleich wieder. Der Pfeil kam an, ohne dass es noch jemand erfuhr, oder ging in der Lücke gar nicht erst hinaus
        pc.mute.store(true, Relaxed);
        if before { drop(peer.write("t", "↓")); wait(100).await; }
        pc.mute.store(false, Relaxed);
        pc.hold.send_replace(true);
        pc.reboot();
        pc.ptys.lock().unwrap().insert("t".into(), Some("Prompt> ".into()));
        until("abgerissen", || !peer.connected()).await;
        if !before { drop(peer.write("t", "↓")); }
        let shown = glass.said().len();
        until("neues Bild", || glass.said().len() > shown && glass.said().last().is_some_and(|x| x == "da") && peer.showing("t").is_some()).await;
        // Sie liegt schon da, wenn mit der ersten Quittung herauskommt, dass der Pfeil verloren ist
        let mut job = Box::pin(reply(&peer, "\r"));
        assert!(timeout(Duration::from_millis(1), &mut job).await.is_err());
        pc.hold.send_replace(false);
        assert_eq!(end(job.await), "remote.errOffline", "tells {tells}");
        wait(1000).await;
        assert_eq!((pc.typed(), told.text()), (if before { "alt ↓" } else { "alt " }.into(), "↓".into()), "tells {tells}");
        assert_eq!(end(reply(&peer, "1").await), "", "die nächste geht wieder");
        // Die erste Quittung der neuen Leitung lässt auf sich warten
        for wants in [true, false] {
            pc.hold.send_replace(true);
            pc.cut();
            until("abgerissen", || !peer.connected()).await;
            let shown = glass.said().len();
            until("wieder da", || glass.said().len() > shown && glass.said().last().is_some_and(|x| x == "da") && peer.showing("t").is_some()).await;
            let from = tokio::time::Instant::now();
            if wants { assert_eq!((end(reply(&peer, "zu spät").await), from.elapsed().as_secs()), ("remote.errOffline".into(), 15)); } else { assert!(timeout(Duration::from_millis(1), reply(&peer, "zurückgenommen")).await.is_err()); }
            pc.hold.send_replace(false);
            wait(30_000).await;
            assert!(peer.connected());
        }
        assert_eq!(pc.typed(), if before { "alt ↓1" } else { "alt 1" }, "tells {tells}");
        peer.close();
    }
}
/// Einmal hin und zurück: Auch eine Absage war dort. Ohne Leitung und beim Abriss sagt es das sofort
#[tokio::test(start_paused = true)]
async fn hin_und_zurueck() {
    let pc = Pc::new(true);
    let (peer, _) = meet(&pc).await;
    wait(1000).await;
    let key = |r: Result<()>| r.err().map(|e| e.msg.key().to_owned()).unwrap_or_default();
    let asked = pc.asked.load(Relaxed);
    assert_eq!((key(peer.echo().await), pc.asked.load(Relaxed)), (String::new(), asked + 1));
    pc.broken.store(1, Relaxed);
    assert_eq!(key(peer.echo().await), "");
    // Langsam ist nicht weg
    pc.slow.store(8000, Relaxed);
    let from = tokio::time::Instant::now();
    assert_eq!(key(peer.echo().await), "");
    assert!(from.elapsed() >= Duration::from_secs(8));
    let (p, from) = (peer.clone(), tokio::time::Instant::now());
    let job = tokio::spawn(async move { p.echo().await });
    wait(1000).await;
    pc.cut();
    assert_eq!(key(job.await.unwrap()), "remote.errLost");
    assert!(from.elapsed() < Duration::from_millis(1100));
    pc.closed.store(true, Relaxed);
    until("abgerissen", || !peer.connected()).await;
    assert_eq!(key(peer.echo().await), "remote.errOffline");
    peer.close();
}
