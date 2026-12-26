//! Eine Gegenstelle, wie ich sie benutze: hält die Leitung, verbindet nach einem Abriss neu, führt den Stand von drüben und hängt offene Terminals von selbst wieder an.
//! Gegenstück zu `client.ts`. Alle Kennungen hier sind die der Gegenstelle, ohne Kurznamen.
use std::{collections::{BTreeMap, HashMap, HashSet, VecDeque}, future::{Future, pending}, hash::{DefaultHasher, Hash, Hasher}, pin::Pin, sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak, atomic::{AtomicBool, Ordering::Relaxed}}, task::{Context, Poll}, time::Duration};

use bytes::{Bytes, BytesMut};
use h2::{RecvStream, SendStream};
use http::{Method, Request, Response, StatusCode, request::Builder};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use tokio::{io::{AsyncRead, AsyncReadExt}, sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch}, time::{Instant, sleep, timeout}};
use tokio_util::sync::CancellationToken;

use crate::{
    hub::{FileKind, Granted, PeerStatus, Submitted, TermSink},
    ident::{b64, random},
    msg::{Fail, Msg, Result},
    proto::RelayError,
    relay::unit,
    routes::{self, EXIT, TERM, cut, read_msg},
    state::{self, State, TermExit, TermInfo},
    tls::TunnelError,
    wire::{self, Joiner, Lines, Session, Torn, Wire, mend, read_all, room},
};

const PROTOCOL: u64 = 1;
/// So lange hält die andere Seite nach einem Abriss Terminals und Reihenfolge der Eingaben fest
const GRACE: Duration = Duration::from_secs(60);
/// Ein Aussetzer von ein paar Sekunden ist keine Meldung wert
const HOLD: Duration = Duration::from_secs(6);
/// So lange wartet ein Aufruf, falls gerade neu verbunden wird
const WAIT: Duration = Duration::from_secs(8);
const CONNECT: Duration = Duration::from_secs(25);
/// Wer so lange nicht angewählt wurde, wird wieder sofort angewählt, sobald er da ist
const RESTED: Duration = Duration::from_secs(60);
/// Abstand der Anwahlen, wenn kaum Aussicht besteht
const RARE: Duration = Duration::from_secs(600);
/// Getipptes von vor einer Minute will niemand mehr losschicken
const INPUT_AGE: Duration = Duration::from_secs(15);
/// Etwas länger, als die andere Seite selbst einem Aufruf gibt
const ANSWER: Duration = Duration::from_secs(150);
const UPLOAD_IDLE: Duration = Duration::from_secs(90);
const MAX_REPLY: usize = 64_000_000;
const MAX_STATE: usize = 64_000_000;
const MAX_UNSAID: usize = 16_000_000;
/// So viel vom Text einer verlorenen Eingabe bekommt die App zurück
const MAX_TOLD: usize = 1_000_000;
/// So viele Terminals merkt es sich höchstens, während die Frage nach allen unterwegs ist. Mehr nennt auch die Antwort nicht
const MAX_TERMS: usize = 1000;
/// So lange sammelt sich, was abgelehnt wurde, bevor es gemeldet wird: Wer ohne Leitung tippt, bekommt sonst je Taste eine Meldung
const GATHER: Duration = Duration::from_millis(700);
/// Zwischen Einfügen und Enter bei einer Werkbank, die selbst nichts prüft: länger als die 400 ms, die sie eine Änderung zurückhält
const LOOK: Duration = Duration::from_millis(600);
/// Längeres nimmt die Werkbank als Auftrag nicht an
const MAX_PROMPT: usize = 2_000_000;
/// Ist eine Eingabe so lange nicht bestätigt, muss die Leitung zeigen, dass sie noch lebt. Im Funkloch stirbt sie sonst unbemerkt und reißt alles Getippte mit
const UNHEARD: Duration = Duration::from_secs(2);
/// Der längste Abstand zwischen zwei Versuchen, solange jemand wartet und die Leitung vor weniger als LATELY noch stand
const HURRY: Duration = Duration::from_secs(2);
pub(crate) const LATELY: Duration = Duration::from_secs(120);
const MAX_TERM: usize = 20_000_000;
/// So viel Text eines Terminals wartet höchstens auf die Oberfläche; ein einzelnes größeres Stück kommt trotzdem durch
const MAX_WAITING: u32 = 4_000_000;
/// So schwer darf eine Zeile des Stands sein, siehe [`wire::weight`]. Ein Stand, in dem jede Liste voll ist, wiegt 130 Millionen
pub(crate) const MAX_STAND: usize = 250_000_000;
/// Ab hier rechnet das Säubern lang genug, dass es den Netzverkehr aufhielte
const BIG: usize = 200_000;

pub(crate) type Later<T> = Pin<Box<dyn Future<Output = T> + Send>>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialError { /** Dieses Gerät ist selbst nicht am Proxy angemeldet, hinaus ging nichts */ NoLogin, Relay(RelayError), Tunnel(TunnelError) }
/// Was der Proxy über sie sagt; Unknown, solange er selbst nicht erreichbar ist
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum There { Yes, No, Unknown, /** Sie habe getrennt, sagt er, und kann es nicht belegen */ Doubted }

/// Was die Gegenstelle vom Hub braucht. Alles kommt aus ihren Aufgaben, nie unter einer Sperre.
pub(crate) trait Owner: Send + Sync {
    /// Neue, bewiesene Leitung
    fn dial(&self) -> Later<std::result::Result<Wire, DialError>>;
    /// Wie die Gegenstelle in Meldungen heißt
    fn name(&self) -> String;
    /// Verbindung, Freigabe oder Stand haben sich geändert
    fn change(&self);
    /// system = `system` aus /hallo; None, wenn es diesmal nicht dabei war
    fn hello(&self, name: &str, version: &str, system: Option<&str>);
    fn term(&self, t: TermInfo);
    fn exit(&self, e: TermExit);
    /// Alle Terminals, die es dort gerade gibt und die freigegeben sind
    fn terms(&self, all: Vec<TermInfo>);
    /// Wählen ist gescheitert. TunnelError::Refused heißt: Die Gegenstelle ist bewiesen und will uns nicht (mehr) kennen
    fn failed(&self, e: DialError);
    /// Sie kennt von uns noch keine oder keine Eingabe mehr: Was hier zu sehen ist, muss man ihr sagen
    fn forgotten(&self);
    /// Getipptes ging verloren, oder niemand weiß, ob es ankam: Terminal, Text (höchstens MAX_TOLD Byte je Terminal), Zahl aller Zeichen
    fn unsent(&self, lost: Vec<(String, String, u64)>, why: Msg);
    /// Ab jetzt wartet hier jemand, und es steht keine Leitung
    fn wanted(&self);
    /// Die Leitung bestätigt nichts mehr. Ist sie tot, ist es die Verbindung zum Proxy meist auch
    fn doubt(&self);
}

struct Unsaid { n: u64, line: Bytes, at: Since, /** von Hand getippt: Geht es verloren, wird es gemeldet */ write: bool, /** gilt nur auf dieser Leitung und wird nach einem Abriss nicht wiederholt */ once: bool, tell: Option<oneshot::Sender<Result<()>>>,
    /** eine Antwort auf eine offene Frage; hier steht danach, wann ihre Quittung kam */ read: Option<Arc<OnceLock<Instant>>> }
/// Ein Augenblick, dessen Alter auch im Schlaf wächst: Dort stehen die Zeitgeber, die Uhr nicht. Wird die Uhr zurückgestellt, gelten die Zeitgeber
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Since { at: Instant, clock: i64 }
impl Since {
    pub fn now() -> Self { Self { at: Instant::now(), clock: now_ms() } }
    fn age(self) -> Duration { self.at.elapsed().max(Duration::from_millis(u64::try_from(now_ms() - self.clock).unwrap_or(0))) }
}
impl Unsaid {
    /// Terminal und Text
    fn typed(&self) -> Option<(String, String)> { if self.write { self.text() } else { None } }
    fn text(&self) -> Option<(String, String)> { let v: Value = serde_json::from_slice(&self.line).ok()?; Some((v[2][0].as_str()?.to_owned(), v[2][1].as_str()?.to_owned())) }
}
/// Was über einzelne Terminals zuletzt kam, je Kennung; None = zu Ende
type News = BTreeMap<String, Option<TermInfo>>;
/// Zählt, solange es lebt
struct Waits<'a>(&'a Peer);
impl<'a> Waits<'a> { fn new(p: &'a Peer) -> Self { p.lock().waiting += 1; p.hurry(); Self(p) } }
impl Drop for Waits<'_> { fn drop(&mut self) { self.0.lock().waiting -= 1; } }
/// Ein ESC im Text beendete das Einfügen, und der Rest wäre getippt
fn plain(text: &str) -> String { text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| matches!(c, '\t' | '\n') || !c.is_control()).collect() }
/// Was ein Terminal von selbst schickt: Antworten auf Abfragen, Blick, Maus. Geht das verloren, fehlt niemandem etwas
fn itself(text: &str) -> bool {
    let nums = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || b == b';');
    let Some(t) = text.strip_prefix('\x1b') else { return false };
    if let Some(p) = t.strip_prefix('P') { return p.ends_with("\x1b\\"); }
    if let Some(o) = t.strip_prefix(']') { return o.starts_with(|c: char| c.is_ascii_digit()); }
    let Some(c) = t.strip_prefix('[') else { return false };
    if let Some(m) = c.strip_prefix('M') { return m.chars().count() == 3; }
    if let Some(m) = c.strip_prefix('<') { return m.strip_suffix(['M', 'm']).is_some_and(nums); }
    let c = c.strip_prefix(['?', '>']).unwrap_or(c);
    matches!(c, "I" | "O") || c.strip_suffix("$y").or_else(|| c.strip_suffix(['c', 'n', 'R', 't'])).is_some_and(nums)
}
/// Legt Getipptes zu dem, was demselben Terminal schon fehlt
fn note(all: &mut Vec<(String, String, u64)>, pty: String, text: &str) {
    if text.is_empty() || itself(text) { return; }
    let i = all.iter().position(|x| x.0 == pty).unwrap_or_else(|| { all.push((pty, String::new(), 0)); all.len() - 1 });
    let x = &mut all[i];
    x.1.push_str(&text[..text.floor_char_boundary(MAX_TOLD.saturating_sub(x.1.len()))]);
    x.2 += text.chars().count() as u64;
}
/// Quittung der anderen Seite: bis zu welcher Eingabe sie ist und welche davon sie ablehnte. no: Es gibt das Terminal nicht mehr, oder es ist nicht mehr freigegeben; bis 1.1.x schluckt sie das still.
/// q: Es hätte eine Frage beantwortet, die hier noch nicht zu sehen war; bis 1.2.x prüft sie das nicht
struct Ack { a: u64, no: Vec<u64>, q: Vec<u64> }
impl Ack {
    fn read(line: &[u8]) -> Option<Self> {
        let v = serde_json::from_slice::<Value>(line).ok()?;
        let list = |k: &str| v[k].as_array().map(|n| n.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        Some(Self { a: v["a"].as_u64()?, no: list("no"), q: list("q") })
    }
}
#[derive(Default)]
struct Input { count: u64, /** bis hierher ging schon etwas hinaus */ sent: u64, unsaid: VecDeque<Unsaid>, held: usize }
impl Input {
    /// Nimmt heraus, was so ist
    fn take(&mut self, f: impl Fn(&Unsaid) -> bool) -> Vec<Unsaid> {
        let (out, keep): (Vec<_>, Vec<_>) = self.unsaid.drain(..).partition(f);
        self.unsaid = keep.into();
        self.held = self.unsaid.iter().map(|u| u.line.len()).sum();
        out
    }
}
struct Inner {
    status: PeerStatus,
    granted: Option<Granted>,
    /// Was ihre Werkbank kann, über das Erste hinaus; bleibt stehen, bis sie es neu sagt
    can: Vec<String>,
    there: There,
    /// zählt jede Nachricht des Proxys dazu, ob sie da ist
    heard: u64,
    /// vergebliche Anwahlen in Folge und wann die letzte endete
    tries: u32,
    tried: Option<Instant>,
    /// Ein Mensch wartet darauf: sofort wählen
    urgent: bool,
    /// So viele Aufrufe warten gerade auf eine Leitung
    waiting: usize,
    /// Der Proxy hat die letzte Anwahl abgelehnt. Dann verkürzt niemand den Abstand
    denied: bool,
    busy: bool,
    paused: bool,
    refused: bool,
    /// wann zuletzt eine Leitung stand und riss
    torn: Option<Instant>,
    /// Da kam auf der letzten Leitung zuletzt etwas an: So lange lief die andere Seite sicher noch
    stood: Option<Since>,
    /// abgelehnte Eingaben, die noch zu melden sind
    missed: Vec<(String, String, u64)>,
    last_seen: i64,
    state: Arc<State>,
    indexing: f64,
    hold: Option<CancellationToken>,
    readers: HashMap<String, Arc<Reader>>,
    sizes: HashMap<String, (u16, u16)>,
    /// Mindestens eine davon ist noch nicht drüben
    late: bool,
    /// Zu Ende, mit ihrem Code
    over: HashMap<String, i64>,
    /// Drüben gerade nicht zu haben, und hier sieht ihnen jemand zu
    away: HashSet<String>,
    /// Auf dieser Leitung war zuletzt alles zu sehen, was es gab. Bleibt nach dem Abhängen stehen: Wer antwortet und geht, meinte das Bild von eben
    shown: HashMap<String, Weak<Session>>,
    /// Marke der Frage, die zuletzt zu sehen war, je Terminal; siehe [`Peer::asked`]
    marks: HashMap<String, String>,
    input: Input,
    /// Aufträge je Terminal nacheinander, sonst stünde der Text des einen vor dem Enter des anderen
    turns: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
}
impl Inner {
    fn wanted(&self) -> bool { !self.paused && (self.waiting > 0 || !self.input.unsaid.is_empty() || self.readers.values().any(|r| !r.stop.is_cancelled())) }
}
pub(crate) struct Peer {
    on: Arc<dyn Owner>,
    rt: tokio::runtime::Handle,
    s: Mutex<Inner>,
    live: watch::Sender<Option<Arc<Session>>>,
    /// jetzt wählen
    now: Notify,
    /// es gibt etwas zu tippen
    typed: Notify,
    /// Quittiert oder aufgegeben: Vielleicht wartet nichts mehr
    said: Notify,
    /// Freigabe oder Stand haben sich geändert
    moved: watch::Sender<u64>,
    /// Was der Dauerstrom über Terminals sagt, während die Frage nach allen unterwegs ist. Unter dieser Sperre geht beides hinaus, sonst überholte eine ältere Liste das Neue
    since: Mutex<Option<News>>,
    dead: CancellationToken,
    /// Kennung dieses Laufs: Die andere Seite merkt sich dazu, bis zu welcher Eingabe sie gekommen ist
    run: String,
}

/// Warum eine Verbindung nicht zustande kam
enum NoLine { Dial(DialError), Torn, Versions }
impl From<Torn> for NoLine { fn from(_: Torn) -> Self { Self::Torn } }

impl Peer {
    pub fn new(rt: &tokio::runtime::Handle, on: Arc<dyn Owner>, state: Arc<State>, granted: Option<Granted>, last_seen: i64) -> Arc<Self> {
        let p = Arc::new(Self {
            on, rt: rt.clone(), live: watch::Sender::new(None), now: Notify::new(), typed: Notify::new(), said: Notify::new(), moved: watch::Sender::new(0), since: Mutex::default(), dead: CancellationToken::new(), run: b64(&random::<12>()),
            s: Mutex::new(Inner {
                status: PeerStatus::Offline, granted, can: vec![], there: There::No, heard: 0, tries: 0, tried: None, urgent: false, waiting: 0, denied: false, busy: false, paused: false, refused: false, torn: None, stood: None, missed: vec![], last_seen, state, indexing: 1.0, hold: None,
                readers: HashMap::new(), sizes: HashMap::new(), late: false, over: HashMap::new(), away: HashSet::new(), shown: HashMap::new(), marks: HashMap::new(), input: Input::default(), turns: HashMap::new(),
            }),
        });
        rt.spawn(p.clone().live());
        p
    }
    fn lock(&self) -> MutexGuard<'_, Inner> { self.s.lock().unwrap_or_else(PoisonError::into_inner) }
    fn session(&self) -> Option<Arc<Session>> { self.live.borrow().clone() }
    pub fn connected(&self) -> bool { self.live.borrow().is_some() }
    /// Wie `connected`, aber auch nicht mehr, wenn gerade aufgelegt wurde
    pub fn standing(&self) -> bool { self.session().is_some_and(|l| !l.end.is_cancelled()) }
    pub fn status(&self) -> PeerStatus { self.lock().status }
    pub fn granted(&self) -> Option<Granted> { self.lock().granted }
    pub fn can(&self) -> Vec<String> { self.lock().can.clone() }
    pub fn state(&self) -> Arc<State> { self.lock().state.clone() }
    pub fn indexing(&self) -> f64 { self.lock().indexing }
    pub fn doubted(&self) -> bool { self.lock().there == There::Doubted }
    /// Der angemeldete Proxy oder sie selbst hat zuletzt gesagt, dass es keine Leitung gibt. Gilt nur, solange er angemeldet ist
    pub fn refused(&self) -> bool { self.lock().refused }
    pub fn refuse(&self, on: bool) { self.lock().refused = on; }
    pub fn last_seen(&self) -> i64 { self.lock().last_seen }
    fn failed(&self, key: &str) -> Fail { Msg::with(key, "name", self.on.name()).into() }
    fn torn(&self) -> Fail { self.failed("remote.errLost") }

    /* ---------------------------------------------------------------- Verbinden */

    /// Der Proxy sagt, ob sie da ist. Eine Leitung, die noch steht, glaubt ihm das Gegenteil nicht. Den Abstand zwischen zwei Anwahlen hebt sein Wort nicht auf, sonst
    /// ließe er dieses Gerät mit „weg“ und „da“ im Wechsel ohne Pause wählen; erst nach RESTED zählt sie wieder als neu.
    pub fn there(self: &Arc<Self>, there: There) {
        let mut s = self.lock();
        // Nicht da ist sie dann ohnehin; erst „da“ oder eine neue Anmeldung räumt den Zweifel aus
        if !(s.there == There::Doubted && there == There::No) { s.there = there; }
        s.heard += 1;
        if there == There::Yes {
            if s.tried.is_none_or(|t| t.elapsed() > RESTED) { s.tries = 0; }
            if !self.connected() && !s.busy { self.now.notify_one(); }
        } else if !s.busy { drop(s); self.settle(); }
    }
    /// Zurück im Vordergrund oder anderes Netz: Bestehendes prüfen, sonst gleich wählen
    pub fn check(self: &Arc<Self>) {
        let mut s = self.lock();
        s.tries = 0;
        match self.session() { Some(l) => l.check(), None if matches!(s.there, There::Yes | There::Doubted) && !s.busy => self.dial_now(&mut s), None => {} }
    }
    fn dial_now(&self, s: &mut Inner) { s.urgent = true; self.now.notify_one(); }
    /// Legt auf und wählt nicht mehr, bis es weitergeht. Was zu sehen war, bleibt stehen.
    pub fn pause(self: &Arc<Self>, on: bool) {
        let mut s = self.lock();
        if s.paused == on { return; }
        s.paused = on;
        if on {
            s.refused = false;
            if let Some(h) = s.hold.take() { h.cancel(); }
            if let Some(l) = self.session() { l.end.cancel(); }
            return;
        }
        s.tries = 0;
        self.dial_now(&mut s);
        drop(s);
        self.settle();
    }
    pub fn close(&self) {
        self.dead.cancel();
        let mut s = self.lock();
        if let Some(h) = s.hold.take() { h.cancel(); }
        for r in s.readers.drain() { r.1.stop.cancel(); }
        let open = std::mem::take(&mut s.input);
        drop(s);
        for u in open.unsaid { if let Some(t) = u.tell { let _ = t.send(Err(self.torn())); } }
    }

    fn set(self: &Arc<Self>, to: PeerStatus) {
        let mut s = self.lock();
        if matches!(to, PeerStatus::Connected | PeerStatus::Versions) && let Some(h) = s.hold.take() { h.cancel(); }
        if std::mem::replace(&mut s.status, to) == to { return; }
        drop(s);
        self.on.change();
    }
    /// Keine Leitung: nach einer Schonfrist zeigen, wie es steht
    fn settle(self: &Arc<Self>) {
        let mut s = self.lock();
        if s.hold.is_some() || s.paused || self.dead.is_cancelled() || self.connected() { return; }
        if s.status != PeerStatus::Connected { drop(s); return self.show(); }
        let hold = CancellationToken::new();
        s.hold = Some(hold.clone());
        let me = self.clone();
        self.rt.spawn(async move { tokio::select! { () = hold.cancelled() => {} () = sleep(HOLD) => { me.lock().hold = None; me.show(); } } });
    }
    fn show(self: &Arc<Self>) {
        let s = self.lock();
        if self.connected() || s.status == PeerStatus::Versions { return; }
        let to = if matches!(s.there, There::No | There::Doubted) { PeerStatus::Offline } else { PeerStatus::Connecting };
        drop(s);
        self.set(to);
    }
    /// Eingaben sind noch nicht bestätigt, jemand hat ein Terminal offen oder wartet auf eine Antwort
    pub fn wanted(&self) -> bool { self.lock().wanted() }
    /// Seit eben wartet jemand: Der Abstand bis zum nächsten Versuch gilt neu, hier und am Proxy
    fn hurry(&self) {
        { let s = self.lock(); if s.there == There::Yes && !s.busy { self.now.notify_one(); } }
        self.on.wanted();
    }
    /// Wie lange nach der letzten Anwahl die nächste frühestens kommt
    fn pace(s: &Inner) -> Duration {
        if s.tries == 0 { return Duration::ZERO; }
        let most = if s.wanted() && !s.denied && s.torn.is_some_and(|t| t.elapsed() < LATELY) { HURRY } else { Duration::from_secs(30) };
        most.min(Duration::from_millis(300) * 2u32.pow((s.tries - 1).min(8))).mul_f64(0.6 + unit() * 0.4)
    }
    fn again(&self) -> Duration {
        let mut s = self.lock();
        s.tries += 1;
        s.tried = Some(Instant::now());
        // Ist sie nicht da, meldet der Proxy ihre Rückkehr. Der seltene Versuch ist nur für den Fall, dass die Meldung verloren ging
        match s.there { There::Yes => Self::pace(&s), There::Doubted => RARE, _ => Duration::from_secs(60) }
    }

    async fn live(self: Arc<Self>) {
        let mut wait: Option<Duration> = None;
        loop {
            let later = async { match wait { Some(d) => sleep(d).await, None => pending().await } };
            let called = tokio::select! { () = self.dead.cancelled() => return, () = self.now.notified() => true, () = later => false };
            let heard = {
                let mut s = self.lock();
                if s.paused { wait = None; continue; }
                let rest = s.tried.map_or(Duration::ZERO, |t| Self::pace(&s).saturating_sub(t.elapsed()));
                if called && !s.urgent && !rest.is_zero() { wait = Some(rest); continue; }
                (s.busy, s.urgent) = (true, false);
                s.heard
            };
            if self.status() == PeerStatus::Offline && self.lock().there == There::Yes { self.set(PeerStatus::Connecting); }
            let made = tokio::select! { () = self.dead.cancelled() => return, r = self.connect() => r };
            { let mut s = self.lock(); s.busy = false; s.denied = matches!(made, Err(NoLine::Dial(DialError::Relay(RelayError::Overloaded | RelayError::Refused | RelayError::NotPaired)))); }
            match &made { Ok(_) => self.refuse(false), Err(NoLine::Versions | NoLine::Dial(DialError::Relay(RelayError::Offline | RelayError::NotPaired))) => self.refuse(true), _ => {} }
            match made {
                Ok(l) => {
                    let since = Instant::now();
                    { let mut s = self.lock(); if s.there == There::Doubted { s.there = There::Yes; } } // bewiesen da, was immer der Proxy sagt
                    self.live.send_replace(Some(l.clone()));
                    if self.lock().paused { l.end.cancel(); }
                    self.rt.spawn(self.clone().type_on(l.clone()));
                    self.rt.spawn(self.clone().list_on(l.clone()));
                    self.set(PeerStatus::Connected);
                    self.on.change();
                    tokio::select! { () = self.dead.cancelled() => return l.end.cancel(), () = l.end.cancelled() => {} }
                    self.live.send_replace(None);
                    self.drop_once();
                    { let mut s = self.lock(); s.last_seen = now_ms(); (s.torn, s.stood) = (Some(Instant::now()), Some(l.heard())); if since.elapsed() > Duration::from_secs(10) { s.tries = 0; } }
                    self.rt.spawn(self.clone().forget_input());
                }
                Err(NoLine::Versions) => { self.lock().granted = None; self.set(PeerStatus::Versions); self.again(); wait = Some(RARE); continue; }
                // Zählt nicht als Versuch: Sonst müsste sie nach jeder Rückkehr in den Vordergrund erst dessen Abstand abwarten
                Err(NoLine::Dial(DialError::NoLogin)) => {
                    self.settle();
                    // Kam ihr „da“ mit der Anmeldung, während diese Anwahl noch an der fehlenden scheiterte, weckt es sonst niemanden mehr
                    { let s = self.lock(); if s.heard != heard && s.there == There::Yes { self.now.notify_one(); } }
                    wait = Some(Duration::from_secs(60));
                    continue;
                }
                Err(NoLine::Dial(e)) => {
                    if e == DialError::Relay(RelayError::Offline) { let mut s = self.lock(); if s.heard == heard && s.there != There::Doubted { s.there = There::No; } }
                    self.on.failed(e);
                }
                Err(NoLine::Torn) => {}
            }
            self.settle();
            wait = Some(self.again());
        }
    }

    async fn connect(self: &Arc<Self>) -> std::result::Result<Arc<Session>, NoLine> {
        let l = Session::open(self.on.dial().await.map_err(NoLine::Dial)?).await?;
        let guard = l.end.clone().drop_guard();
        let first = async {
            let r = Request::get("https://werkbank/hallo").header("x-protokoll", PROTOCOL).header("x-rolle", "client");
            let mut b = read_all(self.open(&l, r).await.map_err(|_| Torn)?, 100_000).await?;
            mend(&mut b);
            wire::read(&b, wire::MAX_VALUE).ok_or(Torn)
        };
        let hello = timeout(CONNECT, first).await.map_err(|_| Torn)??;
        let version = hello["version"].as_str().map(|v| cut(v, 40)).unwrap_or_default().to_owned();
        self.on.hello(hello["name"].as_str().unwrap_or_default(), &version, Some(hello["system"].as_str().unwrap_or_default()));
        if hello["protocol"].as_u64() != Some(PROTOCOL) { return Err(NoLine::Versions); }
        let word = |s: &&str| (1..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let can: Vec<String> = hello["can"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(word).take(50).map(str::to_owned).collect();
        if can.iter().any(|x| x == "submit") { l.submits.store(true, Relaxed); }
        if std::mem::replace(&mut self.lock().can, can.clone()) != can { self.on.change(); }
        self.grant(&hello["granted"]);
        // Der erste ganze Stand darf dauern, solange etwas kommt: Über ein schwaches Netz sind ein paar Megabyte mehr als eine halbe Minute. Kommt nichts mehr, gibt read_stand auf
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(self.clone().stand(l.clone(), version, tx));
        tokio::select! { () = l.end.cancelled() => return Err(NoLine::Torn), r = rx => r.map_err(|_| Torn)? }
        guard.disarm();
        Ok(l)
    }
    fn grant(&self, g: &Value) {
        let level = if g["level"] == "arbeiten" { state::Level::Work } else { state::Level::View };
        let projects = match g["projects"].as_str() { Some("alle") => state::Shared::All, Some("auswahl") => state::Shared::Some, _ => state::Shared::None };
        let new = Some(Granted { projects, level, limits: g["limits"].as_bool() });
        let old = std::mem::replace(&mut self.lock().granted, new);
        if old == new { return; }
        self.moved.send_modify(|n| *n += 1);
        self.on.change();
        self.late_sizes();
    }
    /// Solange nur Ansehen gilt oder keine Leitung steht, bleibt eine gewünschte Größe hier liegen. Die Anzeige sagt sie kein zweites Mal
    fn late_sizes(&self) {
        let due = { let mut s = self.lock(); s.granted.is_some_and(|g| g.level == state::Level::Work) && std::mem::take(&mut s.late) };
        if due { for (id, (cols, rows)) in self.shown_sizes() { self.resize(&id, cols, rows); } }
    }

    /// Dauerstrom: der Stand als Unterschiede, dazu Ereignisse. Ohne ihn ist die Leitung nichts wert.
    async fn stand(self: Arc<Self>, l: Arc<Session>, version: String, first: oneshot::Sender<()>) {
        let _end = l.end.clone().drop_guard();
        tokio::select! { () = l.end.cancelled() => {} () = self.dead.cancelled() => {} _ = self.read_stand(&l, &version, first) => {} }
    }
    async fn read_stand(self: &Arc<Self>, l: &Session, version: &str, first: oneshot::Sender<()>) -> Option<()> {
        #[derive(Deserialize)]
        struct Line<'a> { #[serde(borrow)] t: &'a str, #[serde(borrow, default)] x: Option<&'a RawValue> }
        let mut lines = Lines::new(timeout(CONNECT, self.open(l, Request::get("https://werkbank/stand"))).await.ok()?.ok()?, MAX_STATE);
        lines.idle = Some(CONNECT); // Bis zum ersten Stand wählt sonst niemand neu. Danach ist Stille normal
        let (mut first, mut state, mut indexing, mut got) = (Some(first), Arc::new(State::default()), 1.0, 0);
        // Eine Gegenstelle schickt höchstens alle 400 ms einen Unterschied. Jeder kostet hier Rechenzeit, egal wie klein er ist
        let (mut left, mut at) = (5000.0, Instant::now());
        loop {
            let mut line = lines.next().await?;
            got += line.len();
            // Bezahlt wird vor dem Lesen: Auch eine Zeile, mit der hier niemand etwas anfängt, hat gekostet
            left = f64::min(5000.0, left + at.elapsed().as_secs_f64() * 500.0) - 1.0;
            at = Instant::now();
            if left < 0.0 || wire::weight(&line) > MAX_STAND { return None; }
            mend(&mut line);
            let line = line.freeze();
            let text = std::str::from_utf8(&line).ok()?;
            serde_json::from_str::<&RawValue>(text).ok()?;
            let Ok(Line { t, x }) = serde_json::from_str::<Line>(text) else { continue };
            let x = x.map_or("null", RawValue::get);
            if t == "stand" { left -= 49.0; }
            match t {
                "stand" => {
                    let kept = if first.is_some() { self.state() } else { state.clone() };
                    let fresh = first.is_some();
                    let (new, ix) = if x.len() > BIG {
                        let (x, mut ix) = (line.slice_ref(x.as_bytes()), indexing);
                        tokio::task::spawn_blocking(move || Some((step(&kept, fresh, &mut ix, std::str::from_utf8(&x).ok()?), ix))).await.ok()??
                    } else { let mut ix = indexing; (step(&kept, fresh, &mut ix, x), ix) };
                    (state, indexing) = (new, ix);
                    // Was auf einmal zu groß wäre, ist es auch in Stücken
                    if got > MAX_STATE { if state::size_of(&state) > MAX_STATE { return None; } got = 0; }
                    { let mut s = self.lock(); (s.state, s.indexing, s.last_seen) = (state.clone(), indexing, now_ms()); }
                    self.moved.send_modify(|n| *n += 1);
                    match first.take() { Some(f) => { lines.idle = None; let _ = f.send(()); } None => self.on.change() }
                }
                "freigabe" => {
                    let v = wire::read(x.as_bytes(), state::MAX_ENTRY)?;
                    self.grant(&v);
                    if let Some(n) = v["name"].as_str() { self.on.hello(n, version, None); }
                }
                "term" => if let Some(t) = typed::<TermInfo>(&TERM, x) {
                    let mut since = self.since();
                    if let Some(all) = &mut *since && all.len() < MAX_TERMS { all.insert(t.id.clone(), Some(t.clone())); }
                    self.on.term(t);
                },
                "ende" => if let Some(e) = typed::<TermExit>(&EXIT, x) {
                    if let Some(all) = &mut *self.since() && all.len() < MAX_TERMS { all.insert(e.pty_id.clone(), None); }
                    self.rt.spawn(self.clone().ended(e, Duration::from_secs(2)));
                },
                _ => {}
            }
        }
    }

    fn since(&self) -> MutexGuard<'_, Option<News>> { self.since.lock().unwrap_or_else(PoisonError::into_inner) }
    /// Welche Terminals es dort gibt, steht nicht im Stand, und was während eines Abrisses auf- oder zuging, hat niemand gemeldet. Gefragt wird auf jeder neuen Leitung und immer, wenn sich
    /// Freigabe, Projekte oder die Terminals der Sitzungen geändert haben
    async fn list_on(self: Arc<Self>, l: Arc<Session>) {
        let ask = async {
            let (mut moved, mut wait) = (self.moved.subscribe(), Duration::from_secs(2));
            loop {
                let shared = self.shared();
                *self.since() = Some(News::new());
                let Some(mut all) = timeout(ANSWER, self.list(&l)).await.ok().flatten() else {
                    sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(60));
                    continue;
                };
                {
                    let mut since = self.since();
                    let news = since.take().unwrap_or_default();
                    all.retain_mut(|t| match news.get(&t.id) { None => true, Some(None) => { t.exited = true; true } Some(Some(_)) => false });
                    all.extend(news.into_values().flatten());
                    self.on.terms(all);
                }
                while self.shared() == shared { if moved.changed().await.is_err() { return; } }
                // Eine geänderte Freigabe kommt in zwei Zeilen, und beide ändern etwas
                sleep(Duration::from_millis(300)).await;
            }
        };
        tokio::select! { () = l.end.cancelled() => {} () = self.dead.cancelled() => {} () = ask => {} }
    }
    /// None = gerade nicht zu erfahren. Ist gar nichts freigegeben, lehnt sie schon die Frage ab
    async fn list(&self, l: &Session) -> Option<Vec<TermInfo>> {
        let (reply, mut tx) = l.request(Request::post("https://werkbank/ruf/terms").body(()).ok()?, true).await.ok()?;
        let _ = wire::push(&mut tx, Bytes::from_static(b"[]"), true).await;
        let r = reply.await;
        if r.as_ref().is_ok_and(|r| matches!(r.status(), StatusCode::NOT_FOUND | StatusCode::FORBIDDEN)) { return Some(vec![]); }
        let v = self.value(self.head(r).await.ok()?, MAX_REPLY).await.ok()?;
        serde_json::from_value(routes::soft(routes::route("terms")?.result.as_ref()?, v)?).ok()
    }

    /// Wartet kurz, falls gerade neu verbunden wird. asked: Ein Mensch wartet auf die Antwort. Was eine Ansicht von selbst nachlädt, verkürzt keinen Abstand
    async fn ready(&self, limit: Duration, asked: bool) -> Result<Arc<Session>> {
        let (mut rx, from) = (self.live.subscribe(), Since::now());
        if let Some(l) = rx.borrow().clone() { return Ok(l); }
        let hopeless = { let mut s = self.lock(); if s.there == There::Yes && !s.busy && !s.denied { self.dial_now(&mut s); } s.paused || (s.status != PeerStatus::Connected && matches!(s.there, There::No | There::Doubted)) };
        // Vor dem Warten, sonst wüchse der Abstand nach ein paar kurzen Leitungen über jede Geduld hinaus
        let _waits = (asked && !hopeless).then(|| Waits::new(self));
        let come = async { rx.wait_for(Option::is_some).await.ok().and_then(|l| l.clone()) };
        let l = if hopeless || self.dead.is_cancelled() { None } else { tokio::select! { () = self.dead.cancelled() => None, l = timeout(limit, come) => l.ok().flatten() } };
        // Was vor dem Schlaf wartete, ginge sonst Stunden später hinaus
        l.filter(|_| from.age() <= limit).ok_or_else(|| self.failed("remote.errOffline"))
    }
    /// Kopf der Antwort abwarten. Alles ab 400 kommt als Fehler mit dem Text der Gegenstelle.
    async fn open(&self, l: &Session, r: Builder) -> Result<Response<RecvStream>> {
        let r = r.body(()).map_err(|_| Fail::new("remote.errFailed"))?;
        let (reply, _) = l.request(r, false).await.map_err(|_| self.torn())?;
        self.head(reply.await).await
    }
    /// Eine Absage kommt oft, bevor alles hinüber ist
    async fn while_sending(&self, reply: h2::client::ResponseFuture, send: impl Future<Output = Result<()>>) -> Result<Response<RecvStream>> {
        tokio::pin!(reply);
        tokio::select! {
            biased;
            r = &mut reply => self.head(r).await,
            sent = send => match sent {
                Ok(()) => timeout(ANSWER, reply).await.map_err(|_| self.torn()).map(|r| self.head(r))?.await,
                // Nach einem Schreibfehler ist der Grund meist schon unterwegs
                Err(e) => match timeout(Duration::from_secs(1), reply).await { Ok(Ok(r)) if r.status().as_u16() >= 400 => self.head(Ok(r)).await, _ => Err(e) },
            }
        }
    }
    async fn head(&self, r: std::result::Result<Response<RecvStream>, h2::Error>) -> Result<Response<RecvStream>> {
        let r = r.map_err(|_| self.torn())?;
        if r.status().as_u16() < 400 || r.status() == StatusCode::RANGE_NOT_SATISFIABLE { return Ok(r); }
        let mut b = read_all(r, 100_000).await.map_err(|_| self.torn())?;
        mend(&mut b);
        let v = wire::read(&b, wire::MAX_VALUE).ok_or_else(|| self.torn())?;
        Err(read_msg(&v["e"]).unwrap_or_else(|| Msg::new("remote.errFailed")).into())
    }
    async fn value(&self, r: Response<RecvStream>, max: usize) -> Result<Value> {
        let mut b = read_all(r, max).await.map_err(|_| self.torn())?;
        mend(&mut b);
        let v = wire::read(&b, wire::MAX_VALUE).ok_or_else(|| Fail::new("remote.errFailed"))?;
        Ok(if let Value::Object(mut o) = v { o.remove("v").unwrap_or_default() } else { Value::Null })
    }

    /* ---------------------------------------------------------------- Aufrufe und Eingaben */

    /// Ruft eine Methode drüben auf. Wiederholt wird nie: Der Befehl könnte angekommen sein, bevor die Leitung riss.
    /// Wer den Ruf fallen lässt, solange er auf die Leitung wartet, hat ihn aufgegeben: Er geht nie hinaus. Steht sie, läuft er zu Ende, auch wenn niemand mehr zusieht.
    pub async fn call(self: &Arc<Self>, method: &str, args: Vec<Value>) -> Result<Value> {
        let l = self.ready(WAIT, true).await?;
        let q = Request::post(format!("https://werkbank/ruf/{}", encode(method))).body(()).map_err(|_| Fail::new("remote.errFailed"))?;
        let (reply, mut tx) = l.request(q, true).await.map_err(|_| self.torn())?;
        let me = self.clone();
        let run = self.rt.spawn(async move {
            let body = Value::Array(args).to_string().into();
            let r = me.while_sending(reply, async { wire::push(&mut tx, body, true).await.map_err(|_| me.torn()) }).await?;
            me.value(r, MAX_REPLY).await
        });
        run.await.unwrap_or_else(|_| Err(self.torn()))
    }

    /// write, resize und viewing in genau dieser Reihenfolge. Was bei einem Abriss offen ist, kommt nach dem Wiederverbinden, aber nichts Altes und nichts doppelt.
    pub fn input(&self, method: &str, args: Value) -> oneshot::Receiver<Result<()>> { self.queue(method, args, None) }
    /// only: Es gilt nur auf dieser Leitung
    fn queue(&self, method: &str, args: Value, only: Option<&Arc<Session>>) -> oneshot::Receiver<Result<()>> { self.enqueue(method, args, only, None, None) }
    fn enqueue(&self, method: &str, args: Value, only: Option<&Arc<Session>>, read: Option<Arc<OnceLock<Instant>>>, seen: Option<Value>) -> oneshot::Receiver<Result<()>> {
        let (tell, rx) = oneshot::channel();
        let mut s = self.lock();
        let up = self.connected();
        if only.is_some_and(|l| l.end.is_cancelled() || !self.session().is_some_and(|x| Arc::ptr_eq(&x, l))) { drop(s); let _ = tell.send(Err(self.failed("remote.errOffline"))); return rx; }
        // Nach einem Abriss gilt Getipptes so lange, wie es auch auf die Leitung warten dürfte. Nur wenn sie nachweislich nicht da ist, hat das keinen Sinn
        let soon = !s.refused && s.torn.is_some_and(|t| t.elapsed() < INPUT_AGE);
        if self.dead.is_cancelled() || s.paused || !(up || soon || s.status == PeerStatus::Connected) { drop(s); let _ = tell.send(Err(self.failed("remote.errOffline"))); return rx; }
        let n = s.input.count + 1;
        // Eine ältere Werkbank überliest das Vierte
        let line = Bytes::from(seen.map_or_else(|| json!([n, method, args]), |q| json!([n, method, args, q])).to_string() + "\n");
        // So viel unbestätigte Eingabe heißt: Drüben hört niemand mehr zu
        if s.input.held + line.len() > MAX_UNSAID { let _ = tell.send(Err(Fail::new("remote.errSlow"))); return rx; }
        s.input.count = n;
        s.input.held += line.len();
        s.input.unsaid.push_back(Unsaid { n, line, at: Since::now(), write: method == "write" && only.is_none(), once: only.is_some(), tell: Some(tell), read });
        drop(s);
        self.typed.notify_one();
        if !up { self.hurry(); }
        rx
    }
    pub fn write(self: &Arc<Self>, pty: &str, text: &str) -> oneshot::Receiver<Result<()>> {
        if self.gone(pty) { return self.miss(pty, text, self.barred()); }
        let mut rest = text;
        loop {
            let part = cut(rest, 200_000);
            let mut last = self.enqueue("write", json!([pty, part]), None, None, Some(json!({ "q": self.asked(pty) })));
            // Abgelehnt: Der Rest geht dann auch nicht mehr hinaus, sonst käme die Mitte eines Textes an
            if let Ok(Err(e)) = last.try_recv() { return self.miss(pty, rest, e); }
            rest = &rest[part.len()..];
            if rest.is_empty() { return last; } // Quittiert wird der Reihe nach: Die letzte gilt für alle davor
        }
    }
    /// Diese Eingabe geht gar nicht erst hinaus. Gemeldet wird sie gebündelt.
    pub fn miss(self: &Arc<Self>, pty: &str, text: &str, why: Fail) -> oneshot::Receiver<Result<()>> {
        let (tell, rx) = oneshot::channel();
        let first = { let mut s = self.lock(); let first = s.missed.is_empty(); note(&mut s.missed, pty.to_owned(), text); first && !s.missed.is_empty() };
        if first {
            let (me, why) = (self.clone(), why.msg.clone());
            self.rt.spawn(async move { tokio::select! { () = me.dead.cancelled() => {} () = sleep(GATHER) => {} } let all = std::mem::take(&mut me.lock().missed); me.on.unsent(all, why); });
        }
        let _ = tell.send(Err(why));
        rx
    }
    /// Marke der Frage, die hier in diesem Terminal zuletzt zu sehen war, '' = keine. Mit ihr lehnt der PC ab, was inzwischen einer anderen gälte (src/kern/fragen.ts in der Werkbank)
    pub fn asked(&self, pty: &str) -> String { self.lock().marks.get(pty).cloned().unwrap_or_default() }
    /// Dieses Terminal ist zu Ende oder drüben gerade nicht zu haben. Eine ältere Werkbank sagte zu Getipptem dort nichts
    fn gone(&self, pty: &str) -> bool { let s = self.lock(); s.over.contains_key(pty) || s.away.contains(pty) }
    /// Warum sie eine Eingabe nicht annimmt. Ob es das Terminal nicht mehr gibt oder es nicht mehr freigegeben ist, sagt sie mit Absicht nicht
    fn barred(&self) -> Fail { Fail::new(if self.granted().is_some_and(|g| g.level == state::Level::View) { "remote.errRight" } else { "remote.errRefused" }) }
    pub fn resize(&self, pty: &str, cols: u16, rows: u16) {
        self.lock().sizes.insert(pty.to_owned(), (cols, rows));
        let work = self.granted().is_none_or(|g| g.level == state::Level::Work);
        if !work || matches!(self.input("resize", json!([pty, cols, rows])).try_recv(), Ok(Err(_))) { self.lock().late = true; }
    }
    /// Größen der Terminals, denen hier jemand zusieht
    pub fn shown_sizes(&self) -> Vec<(String, (u16, u16))> { let s = self.lock(); s.readers.iter().filter(|(_, r)| !r.stop.is_cancelled()).filter_map(|(id, _)| Some((id.clone(), *s.sizes.get(id)?))).collect() }

    async fn type_on(self: Arc<Self>, l: Arc<Session>) {
        let _end = l.end.clone().drop_guard();
        // Das Ende zuerst: Was erst danach drankäme, gälte sonst als vielleicht angekommen und ging doch nie hinaus
        tokio::select! { biased; () = l.end.cancelled() => {} () = self.dead.cancelled() => {} _ = self.keep_typing(&l) => {} }
    }
    async fn keep_typing(self: &Arc<Self>, l: &Session) -> std::result::Result<(), Torn> {
        let r = Request::post("https://werkbank/eingabe").header("x-lauf", &self.run).body(()).map_err(|_| Torn)?;
        let (reply, mut tx) = l.request(r, true).await?;
        let mut acks = Lines::new(self.head(reply.await).await.map_err(|_| Torn)?, 1000);
        // Erst die erste Bestätigung sagt, was vor dem Abriss angekommen ist
        self.acked(Ack::read(&acks.next().await.ok_or(Torn)?).ok_or(Torn)?, Some(l));
        let read = async { loop { self.acked(Ack::read(&acks.next().await.ok_or(Torn)?).ok_or(Torn)?, None); } };
        let write = async {
            let (mut sent, mut asked) = (0, Instant::now());
            loop {
                // Eine Antwort, auf die niemand mehr wartet oder die zu lange lag, träfe vielleicht schon die nächste Frage
                self.recall(|u| u.n > sent && (u.at.age() > INPUT_AGE || u.tell.as_ref().is_none_or(oneshot::Sender::is_closed)));
                let (next, oldest) = {
                    let mut s = self.lock();
                    let oldest = s.input.unsaid.front().map(|u| u.at.at);
                    let mut b = BytesMut::new();
                    let from = sent;
                    for u in s.input.unsaid.iter().skip_while(|u| u.n <= from) { if !b.is_empty() && b.len() + u.line.len() > 64 * 1024 { break; } b.extend_from_slice(&u.line); sent = u.n; }
                    s.input.sent = s.input.sent.max(sent);
                    (b.freeze(), oldest)
                };
                if !next.is_empty() { wire::push(&mut tx, next, false).await?; continue; }
                let Some(at) = oldest else { self.typed.notified().await; continue };
                // Gefragt wird höchstens so oft, wie eine Antwort Zeit hat
                let due = (at + UNHEARD).max(asked + UNHEARD);
                if due <= Instant::now() { l.check(); self.on.doubt(); asked = Instant::now() + UNHEARD; continue; }
                tokio::select! { () = self.typed.notified() => {} () = tokio::time::sleep_until(due) => {} }
            }
        };
        tokio::select! { r = read => r, r = write => r }
    }
    /// first: Es ist die erste Quittung auf dieser Leitung
    fn acked(self: &Arc<Self>, ack: Ack, first: Option<&Session>) {
        let (mut done, mut gone, mut barred, mut alone, now) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Instant::now());
        let mut other = Vec::new();
        {
            let mut s = self.lock();
            let looks = s.granted.is_some_and(|g| g.level == state::Level::View);
            let lately = s.stood.is_some_and(|t| t.age() < GRACE);
            let i = &mut s.input;
            while i.unsaid.front().is_some_and(|u| u.n <= ack.a) { if let Some(u) = i.unsaid.pop_front() { if ack.no.contains(&u.n) { barred.push(u) } else if ack.q.contains(&u.n) { other.push(u) } else { done.push(u) } } }
            if let Some(l) = first {
                // Kennt die andere Seite unseren Lauf nicht mehr, weiß niemand, ob das schon Geschickte noch ankam: nicht wiederholen, sondern melden
                let (forgot, old, sent) = (ack.a == 0 && i.sent > 0, i.unsaid.iter().any(|u| u.at.age() > INPUT_AGE), i.sent);
                // Vor Ablauf der GRACE vergisst nur, wer neu gestartet wurde. Dann meint auch das in der Lücke Getippte ein Terminal, das es nicht mehr gibt. Eine neuere lehnt es mit `no` ab, eine ältere schluckt es still
                let reborn = forgot && lately && !l.submits.load(Relaxed);
                let mut lost: HashSet<String> = barred.iter().filter_map(|u| Some(u.typed()?.0)).collect();
                for u in std::mem::take(&mut i.unsaid) {
                    // Eine Antwort gilt nur zusammen mit dem, was vor ihr getippt wurde: Ohne den Pfeil hinunter bestätigte das Enter eine andere Zeile. Hinaus ging hier noch nichts
                    if u.read.is_some() && (old || reborn || u.text().is_none_or(|t| lost.contains(&t.0))) { alone.push(u); continue; }
                    if (forgot && u.n <= sent || looks || old || reborn) && let Some((pty, _)) = u.typed() { lost.insert(pty); }
                    if forgot && u.n <= sent { gone.push(u) }
                    // Aus dem Recht zu tippen wurde inzwischen eines zum Ansehen
                    else if looks && u.write { barred.push(u) }
                    else if old || reborn { gone.push(u) } else { i.unsaid.push_back(u) }
                }
            }
            i.held = i.unsaid.iter().map(|u| u.line.len()).sum();
        }
        let dropped = !gone.is_empty();
        for u in done {
            if let Some(r) = &u.read { let _ = r.set(now); }
            if let Some(t) = u.tell { let _ = t.send(Ok(())); }
        }
        for u in alone { if let Some(t) = u.tell { let _ = t.send(Err(self.failed("remote.errOffline"))); } }
        for u in barred {
            // Auf eine Shell, die eben zu Ende ging, kommt je Taste eine Absage: gebündelt melden
            if let Some((pty, text)) = u.typed() { drop(self.miss(&pty, &text, self.barred())); }
            if let Some(t) = u.tell { let _ = t.send(Err(self.barred())); }
        }
        for u in other {
            if let Some((pty, text)) = u.typed() { drop(self.miss(&pty, &text, Fail::new("remote.errAsked"))); }
            if let Some(t) = u.tell { let _ = t.send(Err(Fail::new("remote.errAsked"))); }
        }
        self.said.notify_waiters();
        self.give_up(gone);
        if first.is_some() && (ack.a == 0 || dropped) { self.on.forgotten(); }
        if first.is_some() { self.late_sizes(); }
    }
    /// Die Leitung ist weg und kommt vielleicht lange nicht wieder: Wer auf eine Quittung wartet, erfährt es nach INPUT_AGE
    async fn forget_input(self: Arc<Self>) {
        loop {
            let Some(at) = self.lock().input.unsaid.front().map(|u| u.at) else { return };
            tokio::select! { () = self.dead.cancelled() => return, () = tokio::time::sleep_until(at.at + INPUT_AGE) => {} }
            if self.connected() { return; }
            let gone: Vec<_> = { let mut s = self.lock(); if s.input.unsaid.front().is_none_or(|u| u.at != at) { continue; } s.input.held = 0; s.input.unsaid.drain(..).collect() };
            self.give_up(gone);
        }
    }
    /// Das kommt nicht mehr an, oder niemand weiß, ob es ankam. Nie still: Wer es tippte, erfährt, was es war
    fn give_up(&self, gone: Vec<Unsaid>) {
        let mut all = vec![];
        for u in gone {
            if let Some((pty, text)) = u.typed() { note(&mut all, pty, &text); }
            if let Some(t) = u.tell { let _ = t.send(Err(self.torn())); }
        }
        self.said.notify_waiters();
        if !all.is_empty() { self.on.unsent(all, self.torn().msg); }
    }
    /// Die Leitung ist weg: Was nur auf ihr galt, geht auf der nächsten nicht mehr hinaus. errOffline: Es ging auch auf dieser nicht hinaus
    fn drop_once(&self) {
        let (sent, gone) = { let mut s = self.lock(); (s.input.sent, s.input.take(|u| u.once)) };
        for u in gone { if let Some(t) = u.tell { let _ = t.send(Err(if u.n <= sent { self.torn() } else { self.failed("remote.errOffline") })); } }
        self.said.notify_waiters();
    }

    /* ---------------------------------------------------------------- Antworten auf offene Fragen */

    /// Beantwortet, was gerade zu sehen ist. Eine Antwort, die später oder auf ein anderes Bild trifft, erteilte vielleicht die nächste Freigabe, die noch niemand gesehen hat. Darum gilt sie nur auf
    /// der Leitung, die beim Aufruf steht und auf der dieses Terminal schon ganz zu sehen war, geht höchstens einmal hinaus und nie später als INPUT_AGE.
    /// Eingereiht ist sie vor dem ersten `await`, hinter allem, was vorher getippt wurde. Ok heißt: Der PC hat sie geschrieben, und diese Quittung wurde hier in dem Augenblick gelesen. Eine Werkbank bis
    /// 1.1.x quittiert auch, was sie nicht angenommen hat. `remote.errLost`: Niemand weiß, ob sie ankam. Alles andere heißt, dass sie nicht ankam. Über `unsent` kommt davon nichts.
    /// Wer den Aufruf fallen lässt, nimmt sie zurück, solange sie noch nicht hinaus ist.
    /// seen: die Marke aus [`Peer::asked`], als der Mensch die Taste drückte. Fragt der PC inzwischen etwas anderes oder nichts mehr, kommt `remote.errAsked`
    pub async fn answer(self: &Arc<Self>, pty: &str, data: &str, seen: &str) -> Result<Instant> {
        if self.gone(pty) || self.granted().is_some_and(|g| g.level == state::Level::View) { return Err(self.barred()); }
        if data.len() > 200_000 { return Err(Fail::new("remote.errFailed")); }
        let read = Arc::new(OnceLock::new());
        let l = self.showing(pty).ok_or_else(|| self.failed("remote.errOffline"))?;
        let mut told = self.enqueue("write", json!([pty, data]), Some(&l), Some(read.clone()), Some(json!({ "q": seen, "once": true })));
        let r = match timeout(INPUT_AGE, &mut told).await {
            Ok(r) => r,
            // Drüben nimmt niemand etwas ab. Was noch hier liegt, bleibt hier; was hinaus ist, holt niemand zurück, und dann zählt nur noch die Quittung oder das Ende der Leitung
            Err(_) => { let sent = self.lock().input.sent; self.recall(|u| u.n > sent && u.read.as_ref().is_some_and(|x| Arc::ptr_eq(x, &read))); told.await }
        };
        r.unwrap_or_else(|_| Err(self.torn()))?;
        read.get().copied().ok_or_else(|| self.torn())
    }
    /// Die jetzige Leitung, wenn auf ihr schon alles von diesem Terminal zu sehen war
    pub fn showing(&self, pty: &str) -> Option<Arc<Session>> { self.session().filter(|l| self.lock().shown.get(pty).is_some_and(|x| std::ptr::eq(x.as_ptr(), Arc::as_ptr(l)))) }
    /// Lässt Antworten nicht mehr hinaus
    fn recall(&self, f: impl Fn(&Unsaid) -> bool) {
        let out = { let mut s = self.lock(); if !s.input.unsaid.iter().any(|u| u.read.is_some() && f(u)) { return; } s.input.take(|u| u.read.is_some() && f(u)) };
        for u in out { if let Some(t) = u.tell { let _ = t.send(Err(self.failed("remote.errOffline"))); } }
        self.said.notify_waiters();
    }
    /// Einmal zum PC und zurück, nur auf der Leitung, die jetzt steht. Was er vorher gedruckt und abgeschickt hatte, ist dann meist schon da. Was er antwortet, ist gleich: Auch eine Absage war dort
    pub async fn echo(&self) -> Result<()> {
        let l = self.session().filter(|l| !l.end.is_cancelled()).ok_or_else(|| self.failed("remote.errOffline"))?;
        let q = Request::post("https://werkbank/ruf/terms").body(()).map_err(|_| Fail::new("remote.errFailed"))?;
        let Ok((reply, mut tx)) = l.request(q, true).await else { return Err(self.failed("remote.errOffline")) };
        // Er antwortet vielleicht, bevor alles hinüber ist. Mit dem Kopf war der Weg schon hin und zurück; den Rest abzuwarten lässt nur mehr von der Ausgabe davor ankommen
        let back = async { let _ = wire::push(&mut tx, Bytes::from_static(b"[]"), true).await; let r = reply.await.map_err(|_| Torn)?; let _ = read_all(r, MAX_REPLY).await; Ok(()) };
        tokio::pin!(back);
        let r = tokio::select! {
            r = &mut back => r,
            () = l.end.cancelled() => Err(Torn),
            // Wie bei Getipptem: Bleibt es still, muss die Leitung zeigen, dass sie noch lebt
            () = sleep(UNHEARD) => { l.check(); self.on.doubt(); tokio::select! { r = &mut back => r, () = l.end.cancelled() => Err(Torn) } }
        };
        r.map_err(|_: Torn| self.torn())
    }

    /* ---------------------------------------------------------------- Aufträge */

    /// Fügt einen Auftrag in ein Claude-Terminal ein und schickt ihn ab, aber nie in eine offene Frage hinein: Dort bestätigte das Enter „1. Ja“, und niemand hätte es erlaubt.
    /// Läuft höchstens einmal. Fehler heißen „nichts geschrieben“, nur `remote.errLost` heißt „niemand weiß es“. Gemeldet wird hier nichts, das Ergebnis sagt alles.
    /// Wer den Aufruf fallen lässt, bevor etwas hinausging, hat ihn aufgegeben; danach läuft er zu Ende.
    pub async fn submit(self: &Arc<Self>, pty: &str, text: &str) -> Result<Submitted> {
        let (text, from) = (Arc::<str>::from(plain(text)), Since::now());
        if text.encode_utf16().count() > MAX_PROMPT { return Err(Fail::new("remote.errFailed")); }
        if self.gone(pty) { return Err(self.barred()); }
        let mut turn = { let mut s = self.lock(); s.turns.retain(|_, t| Arc::strong_count(t) > 1); s.turns.entry(pty.to_owned()).or_default().clone() }.lock_owned().await;
        loop {
            let l = self.ready(INPUT_AGE.saturating_sub(from.age()), true).await?;
            // Erst muss drüben sein, was vorher getippt wurde: Es kommt auf einem anderen Strom
            tokio::select! { () = l.end.cancelled() => sleep(Duration::from_millis(20)).await, () = self.all_said() => {} () = tokio::time::sleep_until(from.at + INPUT_AGE) => {} }
            if from.age() >= INPUT_AGE { return Err(self.failed("remote.errOffline")); }
            if l.end.is_cancelled() { continue; }
            let (me, pty, text) = (self.clone(), pty.to_owned(), text.clone());
            let run = self.rt.spawn(async move {
                let r = if l.submits.load(Relaxed) { me.submit_there(&l, &pty, &text).await } else { me.submit_here(&l, &pty, &text).await };
                // Sie nimmt nichts mehr an: gerissen, seit sie eben noch stand, oder drüben wird gerade aufgelegt. Dann soll die nächste kommen
                if matches!(r, Ok(None)) { l.end.cancel(); }
                (turn, r)
            });
            match run.await { Ok((t, Ok(None))) => turn = t, Ok((_, Ok(Some(x)))) => return Ok(x), Ok((_, Err(e))) => return Err(e), Err(_) => return Err(self.torn()) }
        }
    }
    async fn all_said(&self) {
        loop {
            let said = self.said.notified();
            tokio::pin!(said);
            said.as_mut().enable();
            if self.lock().input.unsaid.is_empty() { return; }
            said.await;
        }
    }
    /// Der PC prüft selbst, vor dem Einfügen und noch einmal vor dem Enter. Er sieht die Frage zuerst.
    /// None = auf dieser Leitung ging nachweislich nichts hinaus. Das steht hier fest und nie wegen einer Antwort: Was drüben war, darf kein zweites Mal hinaus
    async fn submit_there(&self, l: &Session, pty: &str, text: &str) -> Result<Option<Submitted>> {
        let q = Request::post("https://werkbank/ruf/submit").body(()).map_err(|_| Fail::new("remote.errFailed"))?;
        let Ok((reply, mut tx)) = l.request(q, true).await else { return Ok(None) };
        let r = self.while_sending(reply, async { wire::push(&mut tx, json!([pty, text]).to_string().into(), true).await.map_err(|_| self.torn()) }).await?;
        // Er hat angenommen. Ist die Antwort nicht zu lesen, weiß hier niemand, wie weit er kam
        let v = self.value(r, 10_000).await.map_err(|_| self.torn())?;
        Ok(Some(if v == "sent" { Submitted::Sent } else { Submitted::Pasted }))
    }
    /// Eine Werkbank bis 1.1.x prüft nichts. Hier zählt der letzte Stand, den sie geschickt hat, und der ist immer etwas alt: Die Lücke wird kleiner, nicht null.
    /// None wie bei `submit_there`; `remote.errOffline` kommt hier nur aus der eigenen Warteschlange
    async fn submit_here(&self, l: &Arc<Session>, pty: &str, text: &str) -> Result<Option<Submitted>> {
        let unsent = |e: &Fail| e.msg.key() == "remote.errOffline";
        if self.asks(pty) { return Err(Fail::new("remote.errAsks")); }
        if !text.is_empty() {
            let (all, mut parts) = (format!("\x1b[200~{text}\x1b[201~"), vec![]);
            let mut rest = &all[..];
            while !rest.is_empty() { let part = cut(rest, 200_000); parts.push(self.queue("write", json!([pty, part]), Some(l))); rest = &rest[part.len()..]; }
            let mut out = false;
            for p in parts { match p.await.unwrap_or_else(|_| Err(self.torn())) { Ok(()) => out = true, Err(e) if !out && unsent(&e) => return Ok(None), Err(e) => return Err(if out { self.torn() } else { e }) } }
            // So lange braucht die Oberfläche von Claude nach dem Einfügen, und so lange hält die Werkbank eine Änderung höchstens zurück
            let since = Since::now();
            sleep(LOOK).await;
            // Hat dieses Gerät dazwischen geschlafen, ist sein Stand von gestern
            if self.asks(pty) || since.age() > LOOK * 4 { return Ok(Some(Submitted::Pasted)); }
        }
        match self.queue("write", json!([pty, "\r"]), Some(l)).await.unwrap_or_else(|_| Err(self.torn())) {
            Ok(()) => Ok(Some(Submitted::Sent)),
            // Ging das Enter nie hinaus, steht der Text nur da
            Err(e) if e.msg.key() != "remote.errLost" && !text.is_empty() => Ok(Some(Submitted::Pasted)),
            Err(e) if unsent(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Ist in diesem Terminal eine Freigabe oder Rückfrage offen, soweit hier bekannt?
    fn asks(&self, pty: &str) -> bool { self.lock().state.sessions.iter().any(|s| s.pty_id.as_deref() == Some(pty) && s.live.as_ref().is_some_and(|l| l.status == state::LiveStatus::Waiting)) }

    /* ---------------------------------------------------------------- Terminals */

    /// Sieht einem Terminal zu, auch über Abrisse hinweg, bis `stop` gilt. resume = dort weitermachen, wo der vorige Zuschauer aufhörte
    pub fn attach(self: &Arc<Self>, pty: &str, sink: Arc<dyn TermSink>, resume: bool) -> CancellationToken {
        let r = Arc::new(Reader { pty: pty.to_owned(), place: Mutex::default(), room: Arc::new(Semaphore::new(MAX_WAITING as usize)), away: Default::default(), stop: CancellationToken::new(), finished: CancellationToken::new(), replaced: CancellationToken::new() });
        let old = { let mut s = self.lock(); s.shown.remove(pty); s.readers.insert(r.pty.clone(), r.clone()) };
        if let Some(o) = &old { o.stop.cancel(); o.replaced.cancel(); }
        let stop = r.stop.clone();
        self.rt.spawn(self.clone().watch(r, sink, old, resume));
        if !self.connected() { self.hurry(); }
        stop
    }
    async fn watch(self: Arc<Self>, r: Arc<Reader>, sink: Arc<dyn TermSink>, old: Option<Arc<Reader>>, resume: bool) {
        if let Some(o) = old {
            o.finished.cancelled().await; // Was der Vorige schon gezeigt hat, steht erst fest, wenn er fertig ist
            if resume { let p = o.place(); *r.place() = p.clone(); }
        }
        let (tx, rx) = mpsc::channel(64);
        // Ein eigener Thread: Kommt die Oberfläche nicht nach, bremst das die andere Seite und sonst niemanden
        let (mine, me) = (r.clone(), self.clone());
        let made = std::thread::Builder::new().name("terminal".into()).stack_size(512 * 1024).spawn(move || mine.show(rx, &*sink, &me));
        if made.is_err() { r.stop.cancel(); r.finished.cancel(); }
        let read = async {
            let (mut at, mut half) = (r.place().clone(), Joiner::default());
            loop {
                let mut rx = self.live.subscribe();
                let l = rx.wait_for(Option::is_some).await.ok().and_then(|l| l.clone())?;
                let (mut moved, shared) = (self.moved.subscribe(), self.shared());
                match tokio::select! { () = l.end.cancelled() => None, e = self.read_term(&l, &r, &mut at, &mut half, &tx) => e } {
                    Some(Over::Ended(code)) => return Some(code),
                    // Entzogen oder unbemerkt zu Ende: Das zu sagen verriete, was es in einem nicht freigegebenen Projekt gibt. Also wieder fragen, wenn sich dort etwas ändert, bis es wiederkommt
                    Some(Over::Away) => {
                        if let Some(code) = self.ended_with(&r.pty) { return Some(code); }
                        self.lock().away.insert(r.pty.clone());
                        if !r.away.swap(true, Relaxed) { tx.send(Show::Away).await.ok()?; }
                        let other = async { while moved.changed().await.is_ok() { if self.shared() != shared || self.ended_with(&r.pty).is_some() { return; } } };
                        tokio::select! { () = l.end.cancelled() => {} () = other => {} }
                    }
                    None => {}
                }
                self.lock().shown.remove(&r.pty);
                sleep(Duration::from_millis(500)).await;
            }
        };
        let code = tokio::select! { () = r.stop.cancelled() => None, () = self.dead.cancelled() => None, c = read => c };
        // Nach dem Ende nimmt es nichts mehr an, auch bis das ausführlichere kommt. Wer abhängt, erfährt nicht mehr, ob es wieder da ist
        { let mut s = self.lock(); if code.is_some() { s.away.insert(r.pty.clone()); } else if s.readers.get(&r.pty).is_none_or(|x| Arc::ptr_eq(x, &r)) { s.away.remove(&r.pty); } }
        if let Some(code) = code {
            let _ = tx.send(Show::End(code)).await;
            drop(tx);
            r.finished.cancelled().await;
            { let mut s = self.lock(); if s.readers.get(&r.pty).is_some_and(|x| Arc::ptr_eq(x, &r)) { s.readers.remove(&r.pty); } }
            // Meist kommt gleich noch das ausführlichere Ende über den Stand, nach einem Abriss nicht mehr
            sleep(Duration::from_millis(1500)).await;
            return self.over(TermExit { pty_id: r.pty.clone(), session_id: String::new(), code, early: false });
        }
        drop(tx);
        r.finished.cancelled().await;
        // Wer bald wiederkommt, macht dort weiter, wo er war. Bis dahin ist nur noch die Stelle gemerkt, die Anzeige ist längst losgelassen
        tokio::select! { () = self.dead.cancelled() => {} () = r.replaced.cancelled() => {} () = sleep(GRACE) => {} }
        let mut s = self.lock();
        if s.readers.get(&r.pty).is_some_and(|x| Arc::ptr_eq(x, &r)) { s.readers.remove(&r.pty); }
    }
    fn ended_with(&self, pty: &str) -> Option<i64> { self.lock().over.get(pty).copied() }
    /// Wovon abhängt, welche Terminals drüben zu haben sind: Freigabe, Projekte und die Terminals der Sitzungen. Die Kennungen als eine Zahl, in die ihre Reihenfolge nicht eingeht
    fn shared(&self) -> (Option<Granted>, u64) {
        let (granted, state) = { let s = self.lock(); (s.granted, s.state.clone()) };
        let sum = |x: &str| { let mut h = DefaultHasher::new(); x.hash(&mut h); h.finish() };
        (granted, state.projects.iter().map(|p| sum(&p.id)).chain(state.sessions.iter().filter_map(|x| x.pty_id.as_deref().map(sum))).fold(0, u64::wrapping_add))
    }
    /// None = abgerissen
    async fn read_term(&self, l: &Arc<Session>, r: &Reader, at: &mut Place, half: &mut Joiner, tx: &mpsc::Sender<Show>) -> Option<Over> {
        #[derive(Deserialize)]
        struct Line<'a> { #[serde(borrow, default)] d: Option<&'a RawValue>, #[serde(borrow, default)] s: Option<&'a RawValue>, #[serde(borrow, default)] n: Option<&'a RawValue>, #[serde(borrow, default)] v: Option<&'a RawValue>, #[serde(borrow, default)] e: Option<&'a RawValue>, #[serde(borrow, default)] q: Option<&'a RawValue> }
        // Lang ist hier nur der Text; alles andere sind ein paar Zeichen
        let small = |x: Option<&RawValue>| x.map(RawValue::get).filter(|x| x.len() < 200).and_then(|x| serde_json::from_str::<Value>(x).ok());
        let mut q = Request::get(format!("https://werkbank/terminal/{}", encode(&r.pty)));
        if !at.id.is_empty() { q = q.header("x-ab", format!("{}:{}", at.id, at.pos + half.open())); }
        let (reply, _) = l.request(q.body(()).ok()?, false).await.ok()?;
        let reply = reply.await.ok()?;
        if matches!(reply.status(), StatusCode::NOT_FOUND | StatusCode::FORBIDDEN) { return Some(Over::Away); }
        if reply.status() != StatusCode::OK { return None; }
        let mut lines = Lines::new(reply, MAX_TERM);
        // Die erste Zeile sagt, ob alles neu kommt oder nur das Verpasste. Damit beginnt der Verlauf
        let (mut past, mut begun) = (Past::Over, false);
        loop {
            let line = tokio::select! {
                biased;
                () = past.silence() => { tx.reserve().await.ok()?.send(Show::Caught(Arc::downgrade(l))); past = Past::Over; continue; }
                l = lines.next() => l?,
            };
            let x: Line = serde_json::from_slice(&line).ok()?;
            if !begun {
                self.lock().away.remove(&r.pty);
                // Solange es nicht zu haben war, zählte unser Blick dort nicht, und die Sitzung könnte geparkt werden
                if r.away.swap(false, Relaxed) { self.on.forgotten(); }
            }
            // Hier wartet es, wenn die Oberfläche nicht nachkommt, und hier kann ein Abriss es abbrechen. Danach darf nichts mehr warten: Gezählt wäre es sonst schon, gezeigt nie
            let size = r.room.clone().acquire_many_owned(MAX_WAITING.min(line.len() as u32)).await.ok()?;
            let mut show = tx.reserve_many(4).await.ok()?;
            let mut say = |x| if let Some(p) = show.next() { p.send(x); };
            if !std::mem::replace(&mut begun, true) && x.n.is_none() { say(Show::Resumed); past = Past::unknown(); }
            if let Some(d) = x.d.map(RawValue::get).filter(|d| d.starts_with('"')) {
                let (mut text, mut units) = half.text(d);
                // Verlauf und Neues in einem Stück: genau dazwischen trennen
                if let Past::Till(end, _) = past && let Some(first) = end.checked_sub(at.pos).filter(|n| (1..units).contains(n)) {
                    let (cut, n) = split(&text, first);
                    let rest = text.split_off(cut);
                    let size = r.room.clone().try_acquire_many_owned(0).ok()?;
                    say(Show::Text(std::mem::replace(&mut text, rest), n, size));
                    say(Show::Caught(Arc::downgrade(l)));
                    past = Past::Over;
                    at.pos += n;
                    units -= n;
                }
                at.pos += units;
                if units > 0 { say(Show::Text(text, units, size)); }
            } else if let Some(s) = small(x.s) {
                at.pos += 1;
                let side = |i: usize| s[i].as_u64().filter(|n| (2..=2000).contains(n)).map(|n| n as u16);
                say(Show::Size(side(0).zip(side(1))));
            } else if let Some(n) = small(x.n).as_ref().and_then(Value::as_str) {
                *at = Place { id: n.chars().filter(|c| c.is_ascii_graphic()).take(40).collect(), pos: 0 };
                half.clear();
                say(Show::Fresh(at.id.clone()));
                past = Past::unknown();
            } else if let Some(v) = small(x.v).as_ref().and_then(Value::as_u64) {
                if matches!(past, Past::Quiet(..)) { past = Past::Till(v, Instant::now()); }
            } else if let Some(q) = small(x.q).as_ref().and_then(Value::as_str) { say(Show::Asks(q.to_owned()));
            } else if let Some(e) = small(x.e).as_ref().and_then(Value::as_f64) { return Some(Over::Ended(e as i64)); }
            past.heard();
            if matches!(past, Past::Till(end, _) if at.pos + half.open() >= end) { say(Show::Caught(Arc::downgrade(l))); past = Past::Over; }
        }
    }
    /// Das Ende über den Stand kann den letzten Rest des Terminals überholen: erst den abwarten
    async fn ended(self: Arc<Self>, e: TermExit, wait: Duration) {
        let r = self.lock().readers.get(&e.pty_id).cloned();
        if let Some(r) = r { let _ = timeout(wait, r.finished.cancelled()).await; }
        self.over(e);
    }
    /// Genau einmal je Terminal
    fn over(&self, e: TermExit) {
        if self.dead.is_cancelled() { return; }
        let mut s = self.lock();
        if s.over.len() > 1000 { s.over.clear(); }
        s.away.remove(&e.pty_id);
        if s.over.contains_key(&e.pty_id) { return; }
        s.over.insert(e.pty_id.clone(), e.code);
        s.sizes.remove(&e.pty_id);
        drop(s);
        self.moved.send_modify(|n| *n += 1);
        self.on.exit(e);
    }

    /* ---------------------------------------------------------------- Dateien, Ablage, Tunnel */

    pub async fn file(&self, kind: FileKind, id: &str, rel: Option<&str>, range: Option<&str>) -> Result<Download> {
        let kind = match kind { FileKind::Asset => "asset", FileKind::Thumb => "thumb", FileKind::Meeting => "meeting" };
        let mut url = format!("https://werkbank/datei/{kind}/{}", encode(id));
        if let Some(r) = rel { url = format!("{url}/{}", encode(r)); }
        let mut q = Request::get(url);
        if let Some(r) = range { q = q.header("range", r); }
        let l = self.ready(WAIT, false).await?;
        let r = self.open(&l, q).await?;
        let head = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok());
        let status = r.status().as_u16();
        let length = if status == 416 { Some(0) } else { head("content-length").and_then(|v| v.parse::<u64>().ok()) }.ok_or_else(|| Fail::new("remote.errFailed"))?;
        Ok(Download {
            status, length, content_type: head("content-type").map_or("application/octet-stream", |t| cut(t, 200)).to_owned(), content_range: head("content-range").map(str::to_owned),
            body: Body { left: length, held: 0, s: r.into_body(), torn: self.torn() },
        })
    }

    /// Lädt genau size Byte ins Projekt und liefert den Pfad drüben. Scheitert das Lesen hier, kommt drüben nichts an.
    pub async fn upload(&self, project: &str, name: &str, size: u64, mut from: impl AsyncRead + Send + Unpin, mut progress: impl FnMut(u64) + Send) -> Result<String> {
        let l = self.ready(WAIT, true).await?;
        let q = Request::builder().method(Method::PUT).uri(format!("https://werkbank/ablage?projekt={}&name={}", encode(project), encode(name))).header("content-length", size);
        let (reply, mut tx) = l.request(q.body(()).map_err(|_| Fail::new("remote.errFailed"))?, true).await.map_err(|_| self.torn())?;
        let send = async {
            let (mut sent, mut buf) = (0, BytesMut::with_capacity(64 * 1024));
            while sent < size {
                let want = usize::try_from(size - sent).unwrap_or(usize::MAX).min(64 * 1024);
                buf.reserve(want);
                let n = (&mut from).take(want as u64).read_buf(&mut buf).await.map_err(|_| Fail::new("remote.errFailed"))?;
                if n == 0 { return Err(Fail::new("remote.errFailed")); } // Datei kürzer als angesagt
                while !buf.is_empty() {
                    let n = timeout(UPLOAD_IDLE, room(&mut tx, buf.len())).await.map_err(|_| self.torn())?.map_err(|_| self.torn())?.min(buf.len());
                    sent += n as u64;
                    tx.send_data(buf.split_to(n).freeze(), sent == size).map_err(|_| self.torn())?;
                    progress(sent);
                }
            }
            if size == 0 { tx.send_data(Bytes::new(), true).map_err(|_| self.torn())?; }
            Ok(())
        };
        let r = self.while_sending(reply, send).await?;
        self.value(r, 100_000).await?.as_str().filter(|v| !v.is_empty() && cut(v, 1000) == *v && !v.chars().any(|c| c < ' ')).map(str::to_owned).ok_or_else(|| Fail::new("remote.errFailed"))
    }

    /// Ein Strom zu einem Port auf 127.0.0.1 drüben. Er steht sofort: Was man hineinschreibt, reist gleich mit und wartet drüben, bis die App abgehoben hat. Jede Verbindung zu einer
    /// Web-App trägt nur eine Anfrage, und erst die Zusage abzuwarten kostete jede einen Umlauf mehr.
    pub async fn tcp(&self, port: u16) -> Result<Pipe> {
        let l = self.ready(WAIT, false).await?;
        let q = Request::post(format!("https://werkbank/tcp/{port}")).body(()).map_err(|_| Fail::new("remote.errFailed"))?;
        let (reply, tx) = l.request(q, true).await.map_err(|_| self.torn())?;
        Ok(Pipe { tx, rx: Answer::Due(reply), rest: Bytes::new(), shut: false })
    }
}

/// Der erste Unterschied eines Stroms ist der ganze Stand. Was sich gegenüber dem vorigen nicht geändert hat, bleibt trotzdem dasselbe `Arc`.
fn step(kept: &State, fresh: bool, indexing: &mut f64, x: &str) -> Arc<State> {
    if !fresh { return Arc::new(state::apply(kept, indexing, x)); }
    let new = state::apply(&State::default(), indexing, x);
    Arc::new(state::reuse(kept, new))
}
fn typed<T: serde::de::DeserializeOwned>(s: &routes::Shape, x: &str) -> Option<T> { serde_json::from_value(routes::soft(s, wire::read(x.as_bytes(), state::MAX_ENTRY)?)?).ok() }
pub(crate) fn now_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    #[cfg(test)]
    let now = now + SLEPT.get();
    now
}
// So lange hat das Gerät im Test geschlafen: Die Uhr ging weiter, die Zeitgeber standen
#[cfg(test)]
thread_local! { pub(crate) static SLEPT: std::cell::Cell<i64> = const { std::cell::Cell::new(0) }; }
/// Wie encodeURIComponent
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() { if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { out.push(b as char); } else { out.push_str(&format!("%{b:02X}")); } }
    out
}

/* ---------------------------------------------------------------- Zuschauer */

/// Bis hierher ist alles gezeigt. Gezählt wird in UTF-16-Einheiten, eine Größe zählt 1.
#[derive(Clone, Default)]
struct Place { id: String, pos: u64 }
enum Show { Fresh(String), Text(String, u64, OwnedSemaphorePermit), Size(Option<(u16, u16)>), /** ohne Neuanfang geht es weiter */ Resumed, /** Ende des Verlaufs, auf dieser Leitung */ Caught(Weak<Session>), /** Marke der Frage, die mit allem davor zu sehen ist */ Asks(String), Away, End(i64) }
/// Warum ein Terminal nichts mehr schickt, obwohl die Leitung steht
enum Over { /** mit seinem Code */ Ended(i64), /** drüben gerade nicht zu haben, siehe [`TermSink::away`] */ Away }
/// Wo der Verlauf eines Terminals endet, also das, was es schon gab, bevor hier jemand zusah
enum Past {
    /// bis zu dieser Stelle; dazu die letzte Zeile. Verspricht die andere Seite mehr, als sie schickt, soll die Anzeige nicht ewig warten
    Till(u64, Instant),
    /// Eine ältere Werkbank sagt es nicht: Anfang und letzte Zeile, siehe `silence`
    Quiet(Instant, Instant),
    Over,
}
impl Past {
    fn unknown() -> Self { let now = Instant::now(); Self::Quiet(now, now) }
    fn heard(&mut self) { if let Self::Till(_, last) | Self::Quiet(_, last) = self { *last = Instant::now(); } }
    async fn silence(&self) {
        match *self {
            Self::Till(_, last) => tokio::time::sleep_until(last + Duration::from_secs(5)).await,
            Self::Quiet(from, last) => tokio::time::sleep_until((last + Duration::from_millis(300)).min(from + Duration::from_secs(2))).await,
            Self::Over => pending().await,
        }
    }
}
/// Wo ein Text nach `units` UTF-16-Einheiten zu teilen ist, in Byte, und wie viele es dort wirklich sind: Ein Zeichen aus zweien bleibt ganz
fn split(text: &str, units: u64) -> (usize, u64) {
    let mut n = 0;
    for (i, c) in text.char_indices() { if n >= units { return (i, n); } n += c.len_utf16() as u64; }
    (text.len(), n)
}
struct Reader {
    pty: String,
    place: Mutex<Place>,
    /// Platz für wartenden Text, in Byte
    room: Arc<Semaphore>,
    /// Die Anzeige weiß, dass es gerade nicht zu haben ist
    away: AtomicBool,
    stop: CancellationToken,
    finished: CancellationToken,
    /// Ein neuer Zuschauer hat übernommen
    replaced: CancellationToken,
}
impl Reader {
    fn place(&self) -> MutexGuard<'_, Place> { self.place.lock().unwrap_or_else(PoisonError::into_inner) }
    /// Merkt sich, auf welcher Leitung alles zu sehen war. Hat schon ein anderer übernommen, zählt nur, was der zeigt
    fn seen(&self, peer: &Peer, on: Option<Weak<Session>>) {
        let mut s = peer.lock();
        if s.readers.get(&self.pty).is_some_and(|x| !std::ptr::eq(&raw const **x, self)) { return; }
        match on { Some(l) => { s.shown.insert(self.pty.clone(), l); } None => { s.shown.remove(&self.pty); } }
    }
    fn asks(&self, peer: &Peer, mark: String) {
        let mut s = peer.lock();
        if s.readers.get(&self.pty).is_some_and(|x| !std::ptr::eq(&raw const **x, self)) { return; }
        if mark.is_empty() { s.marks.remove(&self.pty); } else { s.marks.insert(self.pty.clone(), mark); }
    }
    fn show(&self, mut rx: mpsc::Receiver<Show>, sink: &dyn TermSink, peer: &Peer) {
        let _done = self.finished.clone().drop_guard();
        while let Some(x) = rx.blocking_recv() {
            if self.stop.is_cancelled() { break; }
            if matches!(x, Show::Fresh(_) | Show::Resumed | Show::Away | Show::End(_)) { self.seen(peer, None); }
            // Nach einem Abriss bleibt sie: Zu sehen ist noch dasselbe Bild, und ob es noch gilt, weiß der PC
            if matches!(x, Show::Fresh(_) | Show::Away | Show::End(_)) { self.asks(peer, String::new()); }
            match x {
                Show::Fresh(id) => { sink.reset(); *self.place() = Place { id, pos: 0 }; }
                Show::Text(t, n, _size) => { sink.data(&t); self.place().pos += n; }
                Show::Size(s) => {
                    if let Some((c, r)) = s { let mine = peer.lock().sizes.get(&self.pty) == Some(&(c, r)); sink.size(c, r, mine, &peer.on.name()); }
                    self.place().pos += 1;
                }
                Show::Resumed => sink.resumed(),
                Show::Caught(l) => { sink.caught_up(); self.seen(peer, Some(l)); }
                Show::Asks(mark) => self.asks(peer, mark),
                Show::Away => sink.away(),
                Show::End(code) => sink.ended(code),
            }
        }
        // Wer hier weitermacht, bekäme das sonst nie zu sehen
        let left = sink.unseen();
        let mut p = self.place();
        match left { Some(n) => p.pos = p.pos.saturating_sub(n), None => *p = Place::default() }
    }
}

pub(crate) struct Download { pub status: u16, pub content_type: String, pub length: u64, pub content_range: Option<String>, pub body: Body }
/// Inhalt mit bekannter Länge. Das Fenster geht erst auf, wenn das vorige Stück abgenommen ist: Wer langsam liest, bremst drüben.
pub(crate) struct Body { s: RecvStream, left: u64, held: usize, torn: Fail }
impl Body {
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> {
        let _ = self.s.flow_control().release_capacity(std::mem::take(&mut self.held));
        if self.left == 0 { return Ok(None); }
        match self.s.data().await {
            Some(Ok(b)) if b.len() as u64 <= self.left => { self.left -= b.len() as u64; self.held = b.len(); Ok(Some(b)) }
            _ => { self.left = 0; Err(self.torn.clone()) }
        }
    }
}

/// Was die App drüben sagt. Erst mit einer 200 gehört es ihr; der Text einer Absage kommt von der Werkbank und darf beim Leser nicht wie die Antwort der App ankommen
enum Answer { Due(h2::client::ResponseFuture), Open(RecvStream), Refused }
/// Ein Strom zu einem Port drüben, von beiden Seiten einzeln zu schließen
pub(crate) struct Pipe { tx: SendStream<Bytes>, rx: Answer, rest: Bytes, shut: bool }
impl Pipe {
    fn gone() -> std::io::Error { std::io::ErrorKind::ConnectionReset.into() }
    pub fn poll_read(&mut self, cx: &mut Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        if let Answer::Due(reply) = &mut self.rx {
            self.rx = match std::task::ready!(Pin::new(reply).poll(cx)) { Ok(r) if r.status() == StatusCode::OK => Answer::Open(r.into_body()), _ => Answer::Refused };
        }
        let Answer::Open(rx) = &mut self.rx else { return Poll::Ready(Err(std::io::ErrorKind::ConnectionRefused.into())) };
        while self.rest.is_empty() {
            match std::task::ready!(rx.poll_data(cx)) { None => return Poll::Ready(Ok(())), Some(Err(_)) => return Poll::Ready(Err(Self::gone())), Some(Ok(b)) => self.rest = b }
        }
        let n = self.rest.len().min(buf.remaining());
        buf.put_slice(&self.rest.split_to(n));
        let _ = rx.flow_control().release_capacity(n);
        Poll::Ready(Ok(()))
    }
    pub fn poll_write(&mut self, cx: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        if self.shut { return Poll::Ready(Err(std::io::ErrorKind::BrokenPipe.into())); }
        if b.is_empty() { return Poll::Ready(Ok(0)); }
        let n = std::task::ready!(wire::poll_room(&mut self.tx, cx, b.len())).map_err(|_| Self::gone())?.min(b.len());
        self.tx.send_data(Bytes::copy_from_slice(&b[..n]), false).map_err(|_| Self::gone())?;
        Poll::Ready(Ok(n))
    }
    pub fn shutdown(&mut self) -> std::io::Result<()> { if std::mem::replace(&mut self.shut, true) { Ok(()) } else { self.tx.send_data(Bytes::new(), true).map_err(|_| Self::gone()) } }
}
