//! Hält die Steuerverbindung zu einem Proxy und wählt darüber an. Gegenstück zu `relay-client.ts`.
use std::{collections::{HashMap, HashSet, VecDeque}, sync::{Arc, Mutex, MutexGuard, PoisonError, Weak}, time::{Duration, SystemTime}};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tokio::{sync::{mpsc, oneshot, watch}, time::{Instant, MissedTickBehavior, interval, sleep_until, timeout}};
use tokio_tungstenite::tungstenite::{Message, protocol::CloseFrame};
use tokio_util::sync::CancellationToken;

use crate::{
    client::LATELY,
    hub::Times,
    ident::{Access, DeviceId, Identity, access_proof, b64, random},
    msg::Msg,
    net::{ConnectError, Line, Net, Route, Socket},
    parting::Parting,
    proto::{self, CONTROL, DEAD, FromProxy, GO, LINE, LOGIN_PURPOSE, MAX_ALLOW, MAX_CONTROL, MAX_FRAME, MAX_PARTINGS, Proxy, RELAY_PROTOCOL, RelayError, close},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelayStatus { Connected, Connecting, Offline }

/// Warum es keine Verbindung zum Proxy gibt
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault { Unreachable, Certificate, NotProxy, Busy, Version, Refused, Duplicate, CodeNeeded, CodeWrong, /** Der öffentliche Code gilt nicht mehr: Diese Fassung ist zu alt */ CodeExpired }
impl Fault {
    pub fn msg(self, host: &str) -> Msg {
        Msg::with(match self {
            Self::Unreachable => "remote.relayUnreachable", Self::Certificate => "remote.relayCertificate", Self::NotProxy => "remote.relayNotProxy", Self::Busy => "remote.relayBusy",
            Self::Version => "remote.relayVersion", Self::Refused => "remote.relayRefused", Self::Duplicate => "remote.relayDuplicate",
            Self::CodeNeeded => "remote.relayCodeNeeded", Self::CodeWrong => "remote.relayCodeWrong", Self::CodeExpired => "remote.relayCodeExpired",
        }, "host", host)
    }
    /// Ein eigener Zugangscode würde helfen
    pub fn code(self) -> bool { matches!(self, Self::CodeNeeded | Self::CodeWrong | Self::CodeExpired) }
    /// Von selbst bessert sich hier so schnell nichts, und zwei gleiche Ausweise würden sich im Kreis verdrängen
    pub fn slow(self) -> bool { self.code() || matches!(self, Self::Duplicate | Self::Version) }
}
const SLOW: Duration = Duration::from_secs(5 * 60);
const ANSWER: Duration = Duration::from_secs(15);
const PICKUP: Duration = Duration::from_secs(20);
/// Kommt auf eine Frage so lange gar nichts, ist die Verbindung tot, auch wenn es noch niemand gemerkt hat
const SILENT: Duration = Duration::from_secs(4);
/// Der längste Abstand zwischen zwei Versuchen, solange jemand wartet und der Proxy vor weniger als LATELY noch da war. Mehr als eine Anmeldung je Sekunde nimmt er nicht an,
/// darum ist es länger, wenn er erreichbar ist und selbst auflegt
const HURRY: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(3));
/// So schnell muss eine Verbindung antworten, die einen Netzwechsel oder einen Schlaf überlebt haben will
const PROBE: Duration = Duration::from_secs(2);

/// Alles kommt aus der Aufgabe dieses Proxys, nie unter einer Sperre
pub(crate) trait RelayEvents: Send + Sync {
    fn status(&self, relay: &Arc<Relay>);
    /// Diese gekoppelten Geräte sind da, die anderen nicht. Kommt nach jeder Anmeldung und jeder neuen Durchlassliste
    fn roster(&self, relay: &Arc<Relay>, there: &HashSet<DeviceId>);
    /// Ein gekoppeltes Gerät ist da oder weg
    fn presence(&self, relay: &Arc<Relay>, id: DeviceId, there: bool);
    /// Der Proxy sagt, die andere Seite habe aufgehoben, vielleicht schon, während wir weg waren. false: Es ist nicht bewiesen oder ließ sich nicht festhalten, er soll es wieder sagen
    fn removed(&self, relay: &Arc<Relay>, id: DeviceId, proof: Option<&str>) -> bool;
    /// Wartet an diesem Proxy gerade jemand auf eine Gegenstelle?
    fn wanted(&self, relay: &Arc<Relay>) -> bool;
}

enum Cmd { Allow, Ask(Value, u64, oneshot::Sender<Result<FromProxy, RelayError>>), Probe }

struct Shared {
    status: RelayStatus,
    fault: Option<Fault>,
    /// None = noch nie gesetzt. Dann darf auch nichts hinaus, denn eine leere Liste hieße: alle trennen.
    allow: Option<Vec<DeviceId>>,
    /// Was dieser Proxy noch auszurichten hat
    partings: Vec<Parting>,
    /// Die wievielte Liste das ist und bis zu welcher der Proxy alles übernommen hat
    rev: u64,
    accepted: u64,
    paused: bool,
    /// Seit dem Verbinden wurde einmal angehalten. Geht es gleich weiter, sähe die Anmeldung sonst nur, dass nichts pausiert, und bliebe auf der alten Verbindung sitzen. Der Proxy sagte dann
    /// nicht neu, wer da ist, und ohne diese Auskunft kommt nach einem Abriss der nächste Versuch erst nach einer Minute
    halted: bool,
}
pub(crate) struct Relay {
    pub proxy: Proxy,
    access: Access,
    me: Identity,
    net: Arc<Net>,
    times: Times,
    events: Weak<dyn RelayEvents>,
    shared: Mutex<Shared>,
    cmd: mpsc::UnboundedSender<Cmd>,
    count: std::sync::atomic::AtomicU64,
    /// Weckt aus der Pause zwischen zwei Versuchen
    wake: tokio::sync::Notify,
    /// Vielleicht wartet seit eben jemand
    nudge: tokio::sync::Notify,
    dead: CancellationToken,
    /// Zählt jeden beendeten Versuch und jeden neuen Zustand
    ends: watch::Sender<u64>,
}

impl Relay {
    #[expect(clippy::too_many_arguments, reason = "ein Aufrufer, und jedes hat seinen eigenen Typ")]
    pub fn open(rt: &tokio::runtime::Handle, proxy: Proxy, access: Access, me: Identity, net: Arc<Net>, times: Times, paused: bool, events: Weak<dyn RelayEvents>) -> Arc<Self> {
        let (cmd, rx) = mpsc::unbounded_channel();
        let r = Arc::new(Self {
            proxy, access, me, net, times, events, cmd, count: Default::default(), wake: Default::default(), nudge: Default::default(), dead: CancellationToken::new(),
            shared: Mutex::new(Shared { status: RelayStatus::Connecting, fault: None, allow: None, partings: vec![], rev: 0, accepted: 0, paused, halted: false }), ends: watch::Sender::new(0),
        });
        let (mine, dead) = (r.clone(), r.dead.clone());
        rt.spawn(async move { tokio::select! { () = dead.cancelled() => {}, () = mine.live(rx) => {} } });
        r
    }
    fn lock(&self) -> MutexGuard<'_, Shared> { self.shared.lock().unwrap_or_else(PoisonError::into_inner) }
    pub fn status(&self) -> RelayStatus { self.lock().status }
    pub fn fault(&self) -> Option<Fault> { self.lock().fault }
    pub fn error(&self) -> Option<Msg> { self.fault().map(|f| f.msg(self.proxy.host())) }

    /// Welche Geräte der Proxy zu mir durchlassen darf. Ersetzt die vorige Liste; Entferntes gilt sofort als getrennt.
    pub fn allow(&self, ids: Vec<DeviceId>, mut partings: Vec<Parting>) {
        partings.drain(..partings.len().saturating_sub(MAX_PARTINGS));
        { let mut s = self.lock(); s.allow = Some(ids.into_iter().take(MAX_ALLOW).collect()); s.partings = partings; s.rev += 1; }
        let _ = self.cmd.send(Cmd::Allow);
    }
    /// Der Proxy hat die zuletzt gesetzte Liste übernommen: Was darauf fehlt, ist jetzt für beide getrennt
    pub fn settled(&self) -> bool { let s = self.lock(); s.allow.is_some() && s.accepted == s.rev }
    /// Wartet, bis die Verbindung steht. War sie zuletzt weg, zählt der alte Befund nicht: Dann entscheidet der nächste Versuch.
    pub async fn ready(&self, limit: Duration) -> Result<(), Option<Msg>> {
        let mut ends = self.ends.subscribe();
        let mut stale = self.status() == RelayStatus::Offline;
        if stale { self.wake_up(); }
        let wait = async {
            loop {
                match self.status() { RelayStatus::Connected => return Ok(()), RelayStatus::Offline if !stale => return Err(self.error()), _ => {} }
                tokio::select! { () = self.dead.cancelled() => return Err(None), r = ends.changed() => if r.is_err() { return Err(None); } }
                stale = false;
            }
        };
        timeout(limit, wait).await.unwrap_or_else(|_| Err(self.error()))
    }
    /// Sofort prüfen und neu verbinden, statt auf den nächsten Versuch zu warten
    pub fn wake_up(&self) { self.wake.notify_one(); self.probe(); }
    /// Muss gleich zeigen, dass sie noch lebt
    pub fn probe(&self) { let _ = self.cmd.send(Cmd::Probe); }
    /// Der Abstand bis zum nächsten Versuch gilt neu
    pub fn nudge(&self) { self.nudge.notify_one(); }
    pub fn pause(&self, on: bool) { { let mut s = self.lock(); s.paused = on; s.halted |= on; } self.wake_up(); }
    pub fn close(&self) { self.dead.cancel(); }

    pub async fn dial(&self, id: DeviceId) -> Result<Line, RelayError> {
        let n = self.number();
        match self.ask(n, proto::dial(n, id)).await? { FromProxy::Line { id: got, key, .. } if got == id => self.line(&key).await, _ => Err(RelayError::Refused) }
    }
    /// Leitung zu dem Gerät, das unter dieser Nummer einlädt
    pub async fn dial_invite(&self, invite: &str) -> Result<Line, RelayError> {
        let n = self.number();
        match self.ask(n, proto::dial_invite(n, invite)).await? { FromProxy::Line { key, .. } => self.line(&key).await, _ => Err(RelayError::Refused) }
    }
    fn number(&self) -> u64 { self.count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1 }
    async fn ask(&self, n: u64, m: Value) -> Result<FromProxy, RelayError> {
        if self.status() != RelayStatus::Connected { return Err(RelayError::ProxyGone); }
        let (tx, rx) = oneshot::channel();
        self.cmd.send(Cmd::Ask(m, n, tx)).map_err(|_| RelayError::ProxyGone)?;
        timeout(ANSWER, rx).await.ok().and_then(Result::ok).unwrap_or(Err(RelayError::ProxyGone))
    }
    /// Löst einen Einmalschlüssel ein. Fertig, sobald auch die andere Seite an der Leitung ist.
    async fn line(&self, key: &str) -> Result<Line, RelayError> {
        let open = async {
            let (mut ws, route) = self.net.open(&self.proxy, &format!("{LINE}{key}"), MAX_FRAME).await.map_err(|e| match e {
                ConnectError::Http(429 | 503) => RelayError::Overloaded,
                ConnectError::Http(_) => RelayError::Refused,
                _ => RelayError::ProxyGone,
            })?;
            loop {
                match ws.next().await {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Text(t))) if t.as_str() == GO => return Ok(Line::new(ws, route)),
                    Some(Ok(Message::Close(f))) => return Err(match f.map_or(0, |f| u16::from(f.code)) { close::NOT_PICKED => RelayError::NotPicked, close::LIMIT => RelayError::Overloaded, _ => RelayError::ProxyGone }),
                    Some(Ok(_)) => return Err(RelayError::Refused),
                    Some(Err(_)) | None => return Err(RelayError::ProxyGone),
                }
            }
        };
        tokio::select! { () = self.dead.cancelled() => Err(RelayError::ProxyGone), r = timeout(PICKUP, open) => r.unwrap_or(Err(RelayError::NotPicked)) }
    }

    /* ---------------------------------------------------------------- Steuerverbindung */

    fn set(self: &Arc<Self>, status: RelayStatus, fault: Option<Fault>) {
        let mut s = self.lock();
        if s.status == status && s.fault == fault { return; }
        (s.status, s.fault) = (status, fault);
        drop(s);
        self.ends.send_modify(|n| *n += 1);
        if let Some(e) = self.events.upgrade() { e.status(self); }
    }

    async fn live(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
        let (mut tries, mut stood) = (0u32, None::<Instant>);
        loop {
            loop {
                { let mut s = self.lock(); if !s.paused { s.halted = false; break; } }
                self.wake.notified().await;
            }
            let end = self.session(&mut rx).await;
            // Wer noch auf eine Antwort wartet, erfährt es sofort: Mit dem Kanalende fällt auch sein Sender
            while let Ok(c) = rx.try_recv() { if let Cmd::Ask(_, _, tx) = c { let _ = tx.send(Err(RelayError::ProxyGone)); } }
            // sonst wächst der Abstand weiter, wenn der Proxy annimmt und gleich wieder auflegt
            if end.lasted > Duration::from_secs(30) { tries = 0; }
            let was = end.welcomed;
            let fault = match end.why { Why::Fault(f) => Some(f), Why::Torn(f) => (!was).then_some(f), Why::Quiet => None };
            if was { stood = Some(Instant::now()); }
            let part = 0.5 + unit() / 2.0;
            let wait = self.times.max.min(self.times.first * 2u32.pow(tries.min(10))).mul_f64(part);
            tries += 1;
            let wait = match fault {
                Some(f) if f.slow() => SLOW.mul_f64(1.0 + unit() / 2.0),
                Some(Fault::Busy | Fault::Refused) => wait.max(self.times.max / 4),
                _ => wait,
            };
            match fault {
                Some(_) => self.set(RelayStatus::Offline, fault),
                None if was => self.set(RelayStatus::Connecting, None),
                None => {}
            }
            self.ends.send_modify(|n| *n += 1);
            let since = Instant::now();
            // Unterwegs reißt es alle paar Sekunden ab. Wer gerade tippt, soll davon nicht immer länger warten
            let most = match fault { None => Some(HURRY.1), Some(Fault::Unreachable) => Some(HURRY.0), _ => None }.filter(|_| stood.is_some_and(|t| t.elapsed() < LATELY));
            loop {
                let hurry = most.filter(|_| self.events.upgrade().is_some_and(|e| e.wanted(&self)));
                tokio::select! {
                    () = self.wake.notified() => { tries = 0; break }
                    () = self.nudge.notified() => {}
                    () = sleep_until(since + hurry.map_or(wait, |h| wait.min(h.mul_f64(part)))) => break,
                }
            }
        }
    }

    async fn session(self: &Arc<Self>, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> End {
        let torn = |f| End { why: Why::Torn(f), welcomed: false, lasted: Duration::ZERO };
        let (mut ws, route) = match self.net.open(&self.proxy, CONTROL, MAX_CONTROL).await {
            Ok(x) => x,
            Err(e) => return torn(match e { ConnectError::Certificate => Fault::Certificate, ConnectError::Http(429 | 503) => Fault::Busy, ConnectError::Unreachable | ConnectError::Http(500..) => Fault::Unreachable, ConnectError::Http(_) => Fault::NotProxy }),
        };
        // Wer die Verbindung annimmt und dann schweigt, ist kein Proxy
        match timeout(ANSWER, self.login(&mut ws)).await { Err(_) => return torn(Fault::NotProxy), Ok(Err(e)) => return e, Ok(Ok(())) => {} }
        let since = Instant::now();
        let why = self.serve(&mut ws, route, rx).await;
        End { why, welcomed: true, lasted: since.elapsed() }
    }
    /// Beantwortet die Frage des Proxys mit einer Unterschrift und wartet auf das Willkommen
    async fn login(self: &Arc<Self>, ws: &mut Socket) -> Result<(), End> {
        let end = |why| End { why, welcomed: false, lasted: Duration::ZERO };
        let mut signed = false;
        loop {
            let text = match ws.next().await {
                Some(Ok(Message::Text(t))) => t,
                Some(Ok(Message::Close(f))) => return Err(end(self.closed(f.as_ref()))),
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return Err(end(Why::Torn(Fault::Unreachable))),
            };
            match proto::read(&text) {
                Some(FromProxy::Question { v, nonce }) if !signed => {
                    signed = true;
                    if v != RELAY_PROTOCOL {
                        let _ = ws.send(Message::Close(Some(CloseFrame { code: close::VERSION.into(), reason: Default::default() }))).await;
                        return Err(end(Why::Fault(Fault::Version)));
                    }
                    let me = self.clone();
                    let Ok(Some(m)) = tokio::task::spawn_blocking(move || me.introduce(&nonce)).await else { return Err(end(Why::Quiet)) };
                    if ws.send(Message::text(m.to_string())).await.is_err() { return Err(end(Why::Torn(Fault::Unreachable))); }
                }
                Some(FromProxy::Welcome) if signed => return Ok(()),
                _ => {}
            }
        }
    }
    fn introduce(&self, nonce: &str) -> Option<Value> {
        let (host, id) = (self.proxy.host(), self.me.id.to_string());
        let sig = self.me.sign_for(LOGIN_PURPOSE, &[host.as_bytes(), nonce.as_bytes(), id.as_bytes()]).ok()?;
        let mut m = json!({ "t": "anmeldung", "v": RELAY_PROTOCOL, "id": id, "host": host, "spki": b64(&self.me.spki), "sig": b64(&sig) });
        if let Access::Own(c) | Access::Public(c) = &self.access { m["zugang"] = b64(&access_proof(c, host, nonce, &id)).into(); }
        Some(m)
    }
    fn closed(&self, f: Option<&CloseFrame>) -> Why {
        Why::Fault(match f.map_or(0, |f| u16::from(f.code)) {
            close::REPLACED => Fault::Duplicate,
            close::VERSION => Fault::Version,
            close::ACCESS => match self.access { Access::None => Fault::CodeNeeded, Access::Own(_) => Fault::CodeWrong, Access::Public(_) => Fault::CodeExpired },
            close::DENIED | close::PROTOCOL => Fault::Refused,
            close::LIMIT => Fault::Busy,
            close::ENDING => return Why::Quiet,
            _ => return Why::Torn(Fault::Unreachable),
        })
    }

    /// Unterschreibt die Trennungen, die noch auszurichten sind
    async fn prove(&self, partings: Vec<Parting>) -> Map<String, Value> {
        if partings.is_empty() { return Map::new(); }
        let me = self.me.clone();
        tokio::task::spawn_blocking(move || partings.into_iter().filter_map(|p| { let proof = p.prove(&me)?; Some((p.id, proof.into())) }).collect()).await.unwrap_or_default()
    }

    async fn serve(self: &Arc<Self>, ws: &mut Socket, route: Route, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Why {
        let gone = Why::Torn(Fault::Unreachable);
        let mut asked: HashMap<u64, oneshot::Sender<Result<FromProxy, RelayError>>> = HashMap::new();
        let mut allowed: HashSet<DeviceId> = HashSet::new();
        // Listen, die hinaus und noch nicht mit „da“ beantwortet sind
        let mut open: VecDeque<u64> = VecDeque::new();
        macro_rules! say { ($m:expr) => { if ws.send(Message::text($m.to_string())).await.is_err() { return gone; } } }
        macro_rules! send_list { () => {
            let list = { let s = self.lock(); s.allow.clone().map(|a| (a, s.partings.clone(), s.rev)) };
            if let Some((ids, partings, rev)) = list { let proofs = self.prove(partings).await; say!(proto::allowed(&ids, proofs)); open.push_back(rev); allowed = ids.into_iter().collect(); }
        } }
        send_list!();
        self.set(RelayStatus::Connected, None);
        let mut beat = interval(self.times.beat);
        beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let (mut heard, mut clock, mut probe) = (Instant::now(), SystemTime::now(), None::<Instant>);
        loop {
            let deadline = probe.unwrap_or(heard + DEAD.max(self.times.beat * 3));
            tokio::select! {
                () = sleep_until(deadline) => return gone,
                _ = beat.tick() => {
                    // Im Schlaf stehen auch die Uhren der Laufzeit, die des Geräts nicht
                    let slept = clock.elapsed().is_ok_and(|d| d > self.times.beat.mul_f64(2.5));
                    clock = SystemTime::now();
                    if slept { probe = Some(Instant::now() + PROBE); }
                    if ws.send(Message::Ping(Default::default())).await.is_err() { return gone; }
                }
                c = rx.recv() => match c {
                    None => return Why::Quiet,
                    Some(Cmd::Allow) => { send_list!(); }
                    Some(Cmd::Ask(m, n, tx)) => {
                        asked.retain(|_, a| !a.is_closed());
                        asked.insert(n, tx);
                        say!(m);
                        if heard.elapsed() > SILENT { probe = Some(probe.unwrap_or(Instant::now() + SILENT)); }
                    }
                    Some(Cmd::Probe) => {
                        if self.lock().halted {
                            let _ = timeout(PROBE, ws.send(Message::Close(Some(CloseFrame { code: 1000.into(), reason: Default::default() })))).await;
                            return Why::Quiet;
                        }
                        if !route.same() { return gone; }
                        probe = Some(probe.unwrap_or(Instant::now() + PROBE));
                        if ws.send(Message::Ping(Default::default())).await.is_err() { return gone; }
                    }
                },
                m = ws.next() => {
                    let text = match m {
                        Some(Ok(Message::Close(f))) => return self.closed(f.as_ref()),
                        Some(Ok(m)) => { heard = Instant::now(); probe = None; if let Message::Text(t) = m { t } else { continue } }
                        Some(Err(_)) | None => return gone,
                    };
                    let Some(events) = self.events.upgrade() else { return Why::Quiet };
                    match proto::read(&text) {
                        Some(FromProxy::There(ids)) => {
                            if let Some(rev) = open.pop_front() { self.lock().accepted = rev; }
                            // Eine Antwort auf eine schon ersetzte Liste sagt nichts über die neue
                            if open.is_empty() { events.roster(self, &ids.into_iter().filter(|x| allowed.contains(x)).collect()); }
                        }
                        Some(FromProxy::Presence(id, there)) => if allowed.contains(&id) { events.presence(self, id, there); },
                        Some(FromProxy::Removed(id, proof)) => {
                            // Quittiert wird nur, was gilt und gespeichert ist. Alles andere sagt der Proxy beim nächsten Verbinden wieder
                            if !allowed.contains(&id) || events.removed(self, id, proof.as_deref()) { say!(proto::receipt(id)); }
                        }
                        Some(m @ FromProxy::Line { n, .. }) => { if let Some(tx) = asked.remove(&n) { let _ = tx.send(Ok(m)); } }
                        Some(m @ FromProxy::Ok(n)) => { if let Some(tx) = asked.remove(&n) { let _ = tx.send(Ok(m)); } }
                        Some(FromProxy::Error(n, e)) => { if let Some(tx) = asked.remove(&n) { let _ = tx.send(Err(e)); } }
                        _ => {}
                    }
                }
            }
        }
    }
}
struct End { why: Why, welcomed: bool, lasted: Duration }
/// Fault: der Proxy hat einen Grund genannt. Torn: abgerissen; nur wer noch nie drin war, meldet das als Fehler. Quiet: in Ordnung, gleich noch einmal.
#[derive(Clone, Copy)]
enum Why { Fault(Fault), Torn(Fault), Quiet }

/// Zufall zwischen 0 und 1, damit nach einem Ausfall nicht alle im selben Augenblick wiederkommen
pub(crate) fn unit() -> f64 { f64::from(u32::from_le_bytes(random())) / f64::from(u32::MAX) }
