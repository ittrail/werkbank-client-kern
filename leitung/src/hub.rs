//! Verwaltet alle Gegenstellen eines reinen Clients: Ausweis, Proxys, Kopplung, Leitungen, Gespeichertes. Gegenstück zu `hub.ts`, ohne alles, was etwas anbietet.
use std::{collections::{BTreeMap, HashMap, HashSet}, future::Future, path::PathBuf, pin::Pin, sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, atomic::{AtomicBool, Ordering}}, task::{Context, Poll}, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{io::{AsyncRead, AsyncWrite, ReadBuf}, sync::{Notify, mpsc, oneshot}, time::{Instant, sleep, timeout}};
use tokio_util::sync::CancellationToken;

use crate::{
    bare, client::{Body, DialError, Later, Owner, Peer, Pipe, There, now_ms}, ident::*, msg::*, net::Net, pairing::{Invitation, PairError, Paired, clean_name, read_link, run_joiner}, parting::{Parting, proves}, peer_of,
    proto::{Proxy, RelayError}, relay::{Fault, Relay, RelayEvents, RelayStatus}, routes::{self, Route, Shape, To, read_msg, safe_name}, state::*, store::Store, tls::{TunnelError, secure}, wire::Wire, with_peer,
};

/* ---------------------------------------------------------------- Was die App mitgibt */

pub struct Options {
    /// Datenordner. Darin liegen `kopplungen.wbk` und je Gegenstelle der letzte Stand, alles verschlüsselt mit `vault_key`. Von Sicherungen ausnehmen.
    pub dir: PathBuf,
    /// Schlüssel aus dem Sicherheitsspeicher, 32 zufällige Byte, bei jedem Start derselbe
    pub vault_key: [u8; 32],
    /// Name des Geräts, solange der Mensch keinen vergeben hat
    pub device_name: String,
    pub signer: Arc<dyn Signer>,
    pub events: Arc<dyn Events>,
    /// Laufzeit für alles im Hintergrund, mit eingeschaltetem Netz und Zeit
    pub runtime: tokio::runtime::Handle,
    /// Äußeres TLS zum Proxy. None = Stammzertifikate des Geräts; unter Android muss davor [`crate::init_android`] gelaufen sein.
    pub tls: Option<Arc<rustls::ClientConfig>>,
    pub times: Times,
    /// Der Proxy, dessen Zugangscode jede App mitbringt; nur Tests ändern ihn, damit keiner den laufenden anwählt
    pub standard: Standard,
}
/// Zeiten für das Wiederverbinden mit dem Proxy; nur Tests ändern sie.
#[derive(Debug, Clone, Copy)]
pub struct Times { pub first: Duration, pub max: Duration, pub beat: Duration }
impl Default for Times { fn default() -> Self { Self { first: Duration::from_millis(500), max: Duration::from_secs(30), beat: Duration::from_secs(25) } } }

pub trait Events: Send + Sync {
    /// Stand, Gegenstellen, Kopplung oder Gerätename haben sich geändert; gebündelt, höchstens alle 50 ms. Danach neu fragen, was zu sehen ist.
    fn changed(&self);
    fn message(&self, kind: MessageKind, text: Msg);
    /// Ein Terminal ist neu, heißt anders oder ist zu Ende. Kennungen tragen die Gegenstelle.
    fn term(&self, _t: TermInfo) {}
    /// Ein Terminal ist zu Ende, nach seinem letzten Rest. Kommt genau einmal, auch wenn niemand zusieht.
    fn exit(&self, _e: TermExit) {}
    /// Das sind jetzt alle Terminals dieser Gegenstelle (Kurzname): Was hier fehlt, gibt es dort nicht mehr, oder es ist nicht mehr freigegeben. Kommt auf jeder neuen Leitung und wenn sich
    /// Freigabe, Projekte oder die Terminals der Sitzungen geändert haben; dazwischen gelten [`Events::term`] und [`Events::exit`]
    fn terms(&self, _peer: &str, _all: Vec<TermInfo>) {}
    /// Diese Eingabe kam nicht an, oder niemand weiß, ob sie ankam. Einmal je Terminal, was kurz hintereinander kam, zusammen. Wer es nicht genauer sagen will, zeigt wenigstens die Meldung.
    fn unsent(&self, lost: Unsent) { self.message(MessageKind::Error, lost.why); }
}
/// Getipptes, das nicht ankam. Der Text kann ein Passwort enthalten: anbieten, ihn noch einmal zu schicken, aber nie ungefragt zeigen oder ins Protokoll schreiben.
#[derive(Clone, PartialEq)]
pub struct Unsent {
    pub pty_id: String,
    /// Der Reihe nach, höchstens 1 MB
    pub text: String,
    /// So viele Zeichen waren es insgesamt
    pub chars: u64,
    /// `remote.errLost`: Es riss dabei ab, vielleicht kam es noch an. Alles andere: Es kam nicht an, etwa weil es das Terminal nicht mehr gibt (`remote.errRefused`) oder hier nur Ansehen gilt (`remote.errRight`)
    pub why: Msg,
}
impl std::fmt::Debug for Unsent { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{} Zeichen für {}: {}", self.chars, self.pty_id, self.why.key()) } }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind { Info, Error }

/// Ein Terminal beim Zusehen
pub trait TermSink: Send + Sync {
    /// Ab hier kommt der ganze Inhalt noch einmal: Bildschirm leeren
    fn reset(&self);
    /// Es geht ohne Neuanfang weiter: Was jetzt kommt, ist das Verpasste. Jedes Anhängen, auch das nach einem Abriss, beginnt mit genau einem von beiden, vor dem ersten Text
    fn resumed(&self);
    /// Ganze Zeichen, auch wenn drüben mitten in einem getrennt wurde
    fn data(&self, text: &str);
    /// Der letzte Aufruf an dieser Senke, genau einmal. So viel vom Ende dessen, was sie bekam, hat niemand gesehen (Text in UTF-16-Einheiten, eine Größe zählt 1): Wer mit `resume` weitermacht, bekommt es noch.
    /// None = nicht einmal der letzte Neuanfang war zu sehen. Dann beginnt auch der Nächste von vorn
    fn unseen(&self) -> Option<u64> { Some(0) }
    /// mine = das ist die Größe, die dieses Gerät zuletzt verlangt hat; by = Name der Gegenstelle
    fn size(&self, cols: u16, rows: u16, mine: bool, by: &str);
    /// Alles Nachgereichte ist da, ab hier läuft es. Kommt nach jedem [`TermSink::reset`] und jedem [`TermSink::resumed`] genau einmal, außer vorher kommt das nächste davon, `away` oder `ended`.
    /// Eine ältere Werkbank nennt das Ende nicht: Dann gelten 300 ms Ruhe, höchstens 2 Sekunden.
    fn caught_up(&self);
    /// Drüben gerade nicht zu haben: Das Terminal ist unbemerkt zu Ende gegangen, etwa bei einem Neustart des PCs, oder es ist nicht mehr freigegeben. Welches von beiden, sagt die andere Seite
    /// mit Absicht nicht. Ein Ende ist das nicht: Kommt es wieder, geht es von selbst mit [`TermSink::resumed`] oder [`TermSink::reset`] weiter. Was jemand bis dahin tippt, kommt als [`Events::unsent`] zurück
    fn away(&self) {}
    /// Zu Ende, mit seinem Code. Danach kommt nichts mehr
    fn ended(&self, code: i64);
}

/* ---------------------------------------------------------------- Was die App zu sehen bekommt */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerStatus {
    Connected, Connecting, Offline,
    /// Eine Seite ist zu alt
    Versions,
    /// Die andere Seite hat die Verbindung aufgehoben: bleibt mit Hinweis stehen, bis der Mensch sie wegklickt
    Removed,
}
/// Betriebssystem des PCs. Sagt er es nicht, ist es Windows: So alt sind nur Werkbanken unter Windows
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os { Windows, Linux, Macos }
impl Os { fn of(name: &str) -> Self { match name { "linux" => Self::Linux, "darwin" => Self::Macos, _ => Self::Windows } } }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Granted {
    pub projects: Shared, pub level: Level,
    /// Zeigt sie mir die Limits ihres Claude-Kontos? None = diese Verbindung hat es noch nicht gesagt; bei einer verbundenen ist die Werkbank dann zu alt und kennt auch `usage` nicht
    pub limits: Option<bool>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct PeerInfo {
    /// Ganze Kennung, 52 Zeichen
    pub id: String,
    /// Kurzname, wie er vorne in Kennungen steht
    pub key: String,
    /// Selbst vergebener Name, sonst der, den sich die Gegenstelle gibt
    pub name: String,
    /// '' oder #rrggbb
    pub color: String,
    pub status: PeerStatus,
    /// Der Proxy sagt, sie habe getrennt, und kann es nicht belegen („Laut Proxy getrennt“). Die Kopplung bleibt, kommt von selbst wieder, falls es nicht stimmt, und lässt sich mit
    /// [`Hub::remove_peer`] entfernen oder über einen neuen Link ersetzen
    pub said_removed: bool,
    pub since: i64,
    pub last_seen: i64,
    /// Adresse des Proxys, etwa `https://werkbank-proxy.example.at`
    pub proxy: String,
    /// Warum ihr Proxy nicht erreichbar ist
    pub proxy_error: Option<Msg>,
    /// Der Proxy verlangt einen Zugangscode, den dieses Gerät nicht oder falsch hat, oder er nimmt den mitgelieferten nicht mehr: Feld dafür anbieten, siehe [`Hub::set_proxy_code`]
    pub proxy_locked: bool,
    /// Was sie mir zeigt; None, solange unbekannt
    pub granted: Option<Granted>,
    /// Was ihre Werkbank kann, etwa `antworten` und `plan`; leer, solange unbekannt oder zu alt dafür
    pub can: Vec<String>,
    /// Version der Werkbank drüben, '' solange unbekannt
    pub version: String,
    /// Bleibt gespeichert, stimmt also schon vor der ersten Verbindung nach dem Start
    pub os: Os,
    /// Fortschritt ihres Verlaufs-Index, 1 = fertig
    pub indexing: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceInfo { pub id: String, pub name: String }
#[derive(Debug, Clone, PartialEq)]
pub struct LinkInfo {
    /// Hostname des Proxys zum Anzeigen
    pub proxy: String,
    /// Kurzname des Einladenden
    pub peer: String,
    /// Der Link bringt einen Zugangscode mit. Der öffentliche zählt nicht
    pub has_code: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairStep { Connecting, Compare, WaitForOther }
#[derive(Debug, Clone, PartialEq)]
pub struct Pairing {
    pub step: PairStep,
    pub peer_name: String,
    /// Sechs Ziffern, die auf beiden Seiten gleich sein müssen; '' solange Connecting
    pub code: String,
    pub proxy: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind { Asset, Thumb, Meeting }
/// Was aus einem Auftrag wurde. Pasted: Der Text steht im Eingabefeld, das Enter fehlt, meist weil inzwischen eine Frage aufging. Nicht noch einmal schicken, sonst steht er doppelt da
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted { Sent, Pasted }

/// Inhalt einer Datei von drüben. Holt nur nach, was abgenommen wird; fallen lassen bricht drüben ab.
pub struct FarFile {
    /// 200, 206 oder 416
    pub status: u16,
    pub content_type: String,
    /// So viel kommt, nicht die Größe der ganzen Datei
    pub length: u64,
    pub content_range: Option<String>,
    body: Body,
}
impl FarFile {
    /// Das nächste Stück, None am Ende. Reißt die Leitung davor, kommt ein Fehler, nie ein stilles Ende.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> { self.body.chunk().await }
}

/// Ein Strom zu einem Port drüben
pub struct Tunnel(Pipe);
impl AsyncRead for Tunnel { fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> { self.0.poll_read(cx, buf) } }
impl AsyncWrite for Tunnel {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> { self.0.poll_write(cx, b) }
    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> { Poll::Ready(Ok(())) }
    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> { Poll::Ready(self.0.shutdown()) }
}

/// Quittung für Getipptes: Ok, sobald die Gegenstelle es ausgeführt hat. Muss nicht abgewartet werden: Was nicht ankommt, sagt [`Events::unsent`].
pub struct Receipt(std::result::Result<oneshot::Receiver<Result<()>>, Fail>);
impl Future for Receipt {
    type Output = Result<()>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match &mut self.0 { Err(e) => Poll::Ready(Err(e.clone())), Ok(rx) => Pin::new(rx).poll(cx).map(|r| r.unwrap_or_else(|_| Err(Fail::new("remote.errFailed")))) }
    }
}

/// Hält das Zusehen an einem Terminal. Fallen lassen hängt ab.
pub struct Attachment(CancellationToken);
impl Drop for Attachment { fn drop(&mut self) { self.0.cancel(); } }

/* ---------------------------------------------------------------- Gespeichertes */

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Aufbau dieser Datei. Eine neuere App-Version zählt höher; was sie schreibt, versteht diese nicht
    v: u32,
    id: String,
    /// Eigenes Zertifikat, Base64url
    cert: String,
    device_name: String,
    peers: Vec<Rec>,
    /// Ansichtssache je Projekt, unter der Kennung samt Kurznamen
    looks: HashMap<String, Look>,
    /// Zugangscodes je Proxy
    codes: BTreeMap<String, String>,
    /// Proxys, die noch nicht wissen, dass hier jemand getrennt wurde
    farewell: Vec<String>,
    /// Was sie ausrichten sollen
    partings: Vec<Parting>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Rec {
    id: String,
    /// selbst vergeben
    name: String,
    their_name: String,
    color: String,
    proxy: String,
    since: i64,
    last_seen: i64,
    version: String,
    /// win32, linux, darwin oder leer
    system: String,
    granted: Option<(Shared, Level)>,
    removed: bool,
    /// Nummer der Einladung, aus der diese Kopplung entstand: Beide Seiten kennen sie, und jede gibt es nur einmal. '', wenn eine ältere Version gekoppelt hat
    pairing: String,
    /// Seit wann ungewiss ist, ob die andere Seite gespeichert hat; die erste Verbindung klärt es
    pending: Option<i64>,
}
impl Rec {
    fn key(&self) -> &str { self.id.get(..10).unwrap_or_default() }
    fn title(&self) -> String { [&*self.name, &*self.their_name, self.key()].into_iter().find(|n| !n.is_empty()).unwrap_or_default().to_owned() }
}
const VERSION: u32 = 1;
const FILE: &str = "kopplungen.wbk";
fn state_file(key: &str) -> String { format!("stand-{key}.wbk") }

/* ---------------------------------------------------------------- Hub */

/// So lange bleibt eine ungewisse Kopplung stehen, wenn die andere Seite uns nicht kennt
const PENDING_MS: i64 = 60_000;
/// Aufrufe an mehrere warten auf keine Gegenstelle länger als das
const SPREAD: Duration = Duration::from_secs(6);
/// So oft darf das Speichern hintereinander scheitern, bevor der Mensch es erfährt
const PATIENCE: u32 = 5;

struct Pair { turn: u64, view: Pairing, origin: String, /** aus dem Link; bleibt erst, wenn die Kopplung steht */ code: Option<String>, cancel: CancellationToken, answer: Option<oneshot::Sender<bool>> }
struct Link { relay: Arc<Relay>, access: Access, allowed: Option<Vec<DeviceId>> }
struct Far {
    key: String,
    peer: Arc<Peer>,
    /// Was die Gegenstelle zuletzt über das hier Sichtbare hörte
    told: Mutex<Value>,
    /// Zuletzt gesicherter Stand
    kept: Mutex<Arc<State>>,
}
#[derive(Default)]
struct Shown { ptys: Vec<String>, session: String }
struct Inner {
    file: Saved,
    me: Option<Identity>,
    on: bool,
    paused: bool,
    relays: HashMap<String, Link>,
    fars: HashMap<String, Arc<Far>>,
    pair: Option<Pair>,
    turn: u64,
    shown: Shown,
    /// Dieselbe Meldung nicht im Sekundentakt: Beim Abriss scheitert oft vieles auf einmal
    told: Vec<(Msg, Instant)>,
    save_at: Option<Instant>,
    unsaved: u32,
}
enum Ev { Changed, Message(MessageKind, Msg), Term(TermInfo), Terms(String, Vec<TermInfo>), Exit(TermExit), Unsent(Unsent) }

struct Core {
    me: Weak<Core>,
    rt: tokio::runtime::Handle,
    signer: Arc<dyn Signer>,
    net: Arc<Net>,
    times: Times,
    standard: Standard,
    default_name: String,
    store: Store,
    /// Immer nur einer schreibt, und jeder den neuesten Stand
    disk: Mutex<()>,
    s: Mutex<Inner>,
    mixer: Mutex<Mixer>,
    bus: mpsc::Sender<Ev>,
    touched: AtomicBool,
    /// Es gibt etwas zu speichern
    dirty: Notify,
    /// Der Ausweis wird gerade geholt
    rising: AtomicBool,
    again: Notify,
    vault: tokio::sync::Mutex<()>,
    dead: CancellationToken,
}

impl Core {
    fn arc(&self) -> Option<Arc<Self>> { self.me.upgrade() }
    fn lock(&self) -> MutexGuard<'_, Inner> { self.s.lock().unwrap_or_else(PoisonError::into_inner) }

    /* ---------------------------------------------------------------- Melden */

    /// Viele kleine Änderungen werden eine Meldung
    fn touch(&self) {
        if self.dead.is_cancelled() || self.touched.swap(true, Ordering::AcqRel) { return; }
        let me = self.me.clone();
        self.rt.spawn(async move { sleep(Duration::from_millis(50)).await; if let Some(me) = me.upgrade() { me.touched.store(false, Ordering::Release); let _ = me.bus.send(Ev::Changed).await; } });
    }
    fn tell(&self, e: Ev) { if !self.dead.is_cancelled() { let _ = self.bus.try_send(e); } }
    fn toast(&self, m: Msg) {
        let mut s = self.lock();
        s.told.retain(|(_, at)| at.elapsed() < Duration::from_secs(5));
        if s.told.iter().any(|(x, _)| *x == m) { return; }
        s.told.push((m.clone(), Instant::now()));
        drop(s);
        self.tell(Ev::Message(MessageKind::Error, m));
    }

    /* ---------------------------------------------------------------- Speichern */

    /// Darf so lange warten. Was niemand noch einmal eingeben könnte, geht mit [`Core::flush`] sofort hinaus.
    fn save(&self, after: Duration) {
        let mut s = self.lock();
        let at = Instant::now() + after;
        if s.save_at.is_none_or(|x| x > at) { s.save_at = Some(at); self.dirty.notify_one(); }
    }
    fn flush(&self) -> bool {
        let _one = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        let data = { let mut s = self.lock(); s.save_at = None; serde_json::to_vec(&s.file) };
        let done = data.map_err(std::io::Error::other).and_then(|d| self.store.write(FILE, &d));
        let mut s = self.lock();
        let Err(e) = done else { s.unsaved = 0; return true };
        // Gibt nicht auf: Ginge eine Trennung verloren, wäre nach dem nächsten Start wieder drin, wer draußen sein sollte
        s.unsaved += 1;
        let n = s.unsaved;
        drop(s);
        if n == PATIENCE { self.toast(Msg::Text(e.to_string())); }
        self.save(Duration::from_millis(200 * 2u64.pow(n.min(8))).min(Duration::from_secs(30)));
        false
    }
    fn flush_states(&self) {
        let fars: Vec<_> = self.lock().fars.values().cloned().collect();
        for f in fars {
            let (now, mut kept) = (f.peer.state(), f.kept.lock().unwrap_or_else(PoisonError::into_inner));
            if Arc::ptr_eq(&now, &kept) { continue; }
            let _one = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
            // Inzwischen getrennt: Dann bleibt hier nichts von ihr liegen
            if !self.lock().fars.get(&f.key).is_some_and(|x| Arc::ptr_eq(x, &f)) { continue; }
            if serde_json::to_vec(&*now).is_ok_and(|d| self.store.write(&state_file(&f.key), &d).is_ok()) { *kept = now; }
        }
    }
    async fn keep_saving(me: Weak<Self>, dead: CancellationToken) {
        let mut states = Instant::now() + Duration::from_secs(30);
        loop {
            let Some(c) = me.upgrade() else { return };
            let at = c.lock().save_at;
            tokio::select! {
                () = dead.cancelled() => return,
                () = c.dirty.notified() => continue,
                () = tokio::time::sleep_until(at.unwrap_or(states).min(states)) => {}
            }
            let due = at.is_some_and(|a| a <= Instant::now());
            let (c2, all) = (c.clone(), states <= Instant::now());
            if all { states = Instant::now() + Duration::from_secs(30); }
            let _ = tokio::task::spawn_blocking(move || {
                if due { c2.flush(); }
                if all { c2.flush_states(); }
            }).await;
        }
    }

    /* ---------------------------------------------------------------- Ausweis und Proxys */

    /// Holt den Schlüssel erst, wenn es etwas zu verbinden gibt. Blockiert niemanden sonst.
    async fn identity(&self) -> std::result::Result<Identity, KeyError> {
        let _one = self.vault.lock().await;
        if let Some(me) = &self.lock().me { return Ok(me.clone()); }
        let (signer, cert) = (self.signer.clone(), URL_SAFE_NO_PAD.decode(&self.lock().file.cert).ok().filter(|c| !c.is_empty()));
        let me = tokio::task::spawn_blocking(move || Identity::load(signer, cert)).await.map_err(|_| KeyError)??;
        let (id, cert) = (me.id.to_string(), URL_SAFE_NO_PAD.encode(me.cert()));
        let mut s = self.lock();
        let (stranger, fresh) = (!s.file.id.is_empty() && s.file.id != id, s.file.id != id || s.file.cert != cert);
        let mut gone = Vec::new();
        if stranger {
            // Etwa eine Sicherung auf einem anderen Gerät: Mit dem neuen Schlüssel kennt uns niemand mehr
            for r in s.file.peers.iter_mut().filter(|r| !r.removed) { r.removed = true; gone.push(r.key().to_owned()); }
            s.file.farewell.clear();
            s.file.partings.clear();
        }
        (s.file.id, s.file.cert, s.me) = (id, cert, Some(me.clone()));
        drop(s);
        if fresh { self.flush(); }
        for key in &gone { self.drop_far(key); }
        if !gone.is_empty() { self.toast(Msg::new("remote.errKeyUnreadable")); }
        self.touch();
        Ok(me)
    }
    /// Ist das Gerät nach dem Einschalten noch gesperrt, gibt es den Schlüssel erst später
    fn rise(&self) {
        let Some(me) = self.arc() else { return };
        if self.rising.swap(true, Ordering::AcqRel) { return; }
        self.rt.spawn(async move {
            let mut wait = Duration::from_secs(1);
            while !me.dead.is_cancelled() && me.identity().await.is_err() {
                tokio::select! { () = me.dead.cancelled() => {} () = me.again.notified() => wait = Duration::from_secs(1), () = sleep(wait) => wait = (wait * 2).min(Duration::from_secs(30)) }
            }
            me.rising.store(false, Ordering::Release);
            me.sync();
        });
    }
    /// Bringt Proxys und Durchlasslisten auf den Stand der Gegenstellen
    fn sync(&self) {
        let mut guard = self.lock();
        let s = &mut *guard;
        if !s.on || self.dead.is_cancelled() { return; }
        let mut need: BTreeMap<String, (Proxy, Vec<DeviceId>)> = BTreeMap::new();
        for url in s.file.farewell.iter().chain(s.pair.as_ref().map(|p| &p.origin)) { if let Some(p) = Proxy::parse(url) { need.entry(url.clone()).or_insert((p, vec![])); } }
        for r in s.file.peers.iter().filter(|r| !r.removed) { if let (Some(p), Some(id)) = (Proxy::parse(&r.proxy), DeviceId::parse(&r.id)) { need.entry(r.proxy.clone()).or_insert((p, vec![])).1.push(id); } }
        if need.is_empty() && s.relays.is_empty() { return; } // ohne Kopplung geht nichts nach außen
        let Some(me) = s.me.clone() else { drop(guard); return self.rise() };
        s.relays.retain(|url, l| { let keep = need.contains_key(url); if !keep { l.relay.close(); } keep });
        for (url, (proxy, ids)) in need {
            let partings: Vec<Parting> = s.file.partings.iter().filter(|p| p.proxy == url).cloned().collect();
            let access = self.standard.access(&url, s.pair.as_ref().filter(|p| p.origin == url).and_then(|p| p.code.clone()).or_else(|| s.file.codes.get(&url).cloned()));
            if s.relays.get(&url).is_some_and(|l| l.access != access) && let Some(l) = s.relays.remove(&url) { l.relay.close(); }
            let l = s.relays.entry(url).or_insert_with(|| {
                let events: Weak<dyn RelayEvents> = self.me.clone();
                Link { relay: Relay::open(&self.rt, proxy, access.clone(), me.clone(), self.net.clone(), self.times, s.paused, events), access, allowed: None }
            });
            if l.allowed.as_ref() != Some(&ids) { l.relay.allow(ids.clone(), partings); l.allowed = Some(ids); }
        }
    }
    /// Die Gegenstellen an diesem Proxy, sofern er noch der aktuelle ist; dazu, ob ihre Kopplung noch ungewiss ist
    fn at_relay(&self, relay: &Arc<Relay>) -> Vec<(DeviceId, Arc<Peer>, bool)> {
        let s = self.lock();
        let url = relay.proxy.origin();
        if !s.relays.get(url).is_some_and(|l| Arc::ptr_eq(&l.relay, relay)) { return vec![]; }
        s.file.peers.iter().filter(|r| r.proxy == url).filter_map(|r| Some((DeviceId::parse(&r.id)?, s.fars.get(r.key())?.peer.clone(), r.pending.is_some()))).collect()
    }

    /* ---------------------------------------------------------------- Gegenstellen */

    fn far(&self, key: &str) -> Result<Arc<Far>> { self.lock().fars.get(key).cloned().ok_or_else(|| Msg::with("remote.errOffline", "name", key).into()) }
    fn start_far(&self, s: &mut Inner, id: DeviceId, state: Arc<State>) {
        let Some(r) = s.file.peers.iter().find(|r| r.id == id.to_string()) else { return };
        let key = id.key();
        let desk = Arc::new(Desk { core: self.me.clone(), id, key: key.clone() });
        let peer = Peer::new(&self.rt, desk, state.clone(), r.granted.map(|(projects, level)| Granted { projects, level, limits: None }), r.last_seen);
        s.fars.insert(key.clone(), Arc::new(Far { key, peer, told: Mutex::new(Value::Null), kept: Mutex::new(state) }));
    }
    fn drop_far(&self, key: &str) {
        let far = self.lock().fars.remove(key);
        if let Some(f) = far { f.peer.close(); }
        let _one = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        self.store.remove(&state_file(key));
    }
    /// Die andere Seite hat aufgehoben: Der Eintrag bleibt mit Hinweis stehen, bis der Mensch ihn wegklickt. false: ließ sich noch nicht speichern
    fn gone(&self, id: DeviceId) -> bool {
        let mut s = self.lock();
        let Some(r) = s.file.peers.iter_mut().find(|r| r.id == id.to_string() && !r.removed) else { return true };
        (r.removed, r.last_seen) = (true, now_ms());
        let name = r.title();
        drop(s);
        self.drop_far(&id.key());
        let saved = self.flush();
        self.sync();
        self.tell(Ev::Message(MessageKind::Info, Msg::with("remote.statusRemoved", "name", name)));
        self.touch();
        saved
    }
    fn erase(&self, id: DeviceId) {
        let mut s = self.lock();
        let Some(i) = s.file.peers.iter().position(|r| r.id == id.to_string()) else { return };
        let (r, key) = (s.file.peers.remove(i), id.key());
        s.file.looks.retain(|x, _| peer_of(x) != key);
        if !r.removed {
            if !s.file.farewell.contains(&r.proxy) { s.file.farewell.push(r.proxy.clone()); }
            s.file.partings.push(Parting { id: r.id, proxy: r.proxy, pairing: r.pairing, at: now_ms() });
        }
        drop(s);
        self.drop_far(&key);
        self.flush();
        self.sync();
        self.touch();
    }
    fn view_of(&self, key: &str) -> Value {
        let s = self.lock();
        let ptys: Vec<&str> = s.shown.ptys.iter().filter(|p| peer_of(p) == key).map(|p| bare(p)).collect();
        json!([ptys, if peer_of(&s.shown.session) == key { bare(&s.shown.session) } else { "" }])
    }

    /* ---------------------------------------------------------------- Kopplung */

    fn check(&self, link: &str) -> Result<Invitation> {
        let s = self.lock();
        let me = DeviceId::parse(&s.file.id);
        let mut i = read_link(link, me.as_ref()).map_err(pair_msg)?;
        i.code = self.standard.own(i.proxy.origin(), &i.code).unwrap_or_default();
        let id = i.peer.to_string();
        // Hat sie laut Proxy getrennt, darf ein neuer Link die alte Kopplung ersetzen; er kommt von ihr
        if let Some(r) = s.file.peers.iter().find(|r| r.id == id && !r.removed && !s.fars.get(r.key()).is_some_and(|f| f.peer.doubted())) { return Err(Msg::with("remote.errAlready", "name", r.title()).into()); }
        // Zwei Gegenstellen mit demselben Kurznamen ließen sich in Kennungen nicht unterscheiden
        if s.file.peers.iter().any(|r| r.id != id && r.key() == i.peer.key()) { return Err(Fail::new("remote.errSameKey")); }
        Ok(i)
    }
    async fn pair_up(self: Arc<Self>, link: String, first: oneshot::Sender<Result<()>>) {
        let ready = async {
            let i = self.check(&link)?;
            let me = self.identity().await.map_err(|_| Fail::new("remote.errNoVault"))?;
            Ok((self.check(&link).map(|_| i)?, me)) // jetzt steht auch fest, ob es der eigene Link ist
        };
        let (i, me) = match ready.await { Ok(x) => x, Err(e) => { let _ = first.send(Err(e)); return; } };
        self.cancel_pairing();
        let (cancel, origin) = (CancellationToken::new(), i.proxy.origin().to_owned());
        let turn = {
            let mut s = self.lock();
            s.on = true;
            s.turn += 1;
            // Geht es hier schon, zählt der Zugangscode aus dem Link nicht. Am Standardproxy verdrängt er auch keinen eigenen, mit dem es gerade nicht geht: Hinein kommt man dort ohne
            let kept = self.standard.at(&origin) && s.file.codes.contains_key(&origin);
            let code = (!i.code.is_empty() && !kept && !s.relays.get(&origin).is_some_and(|l| l.relay.status() == RelayStatus::Connected)).then(|| i.code.clone());
            let view = Pairing { step: PairStep::Connecting, peer_name: String::new(), code: String::new(), proxy: i.proxy.host().to_owned() };
            s.pair = Some(Pair { turn: s.turn, view, origin: origin.clone(), code, cancel: cancel.clone(), answer: None });
            s.turn
        };
        self.sync();
        self.touch();
        let down = || Fail::from(Msg::with("remote.errProxyDown", "host", i.proxy.host()));
        let relay = self.lock().relays.get(&origin).map(|l| l.relay.clone());
        let dialed = async {
            let relay = relay.ok_or_else(down)?;
            relay.ready(Duration::from_secs(12)).await.map_err(|e| e.map_or_else(down, Fail::from))?;
            let line = relay.dial_invite(&i.invite).await.map_err(|e| match e {
                RelayError::ProxyGone => down(),
                RelayError::Offline | RelayError::NotPicked => Fail::new("remote.errInviterAway"),
                RelayError::UnknownInvite => Fail::new("remote.errLinkExpired"),
                RelayError::Overloaded => Fail::new("remote.errProxyBusy"),
                RelayError::NotPaired | RelayError::Refused => Fail::new("remote.errPairLost"),
            })?;
            secure(line, &me, i.peer).await.map_err(|e| Fail::new(if e == TunnelError::WrongPeer { "remote.errPairProof" } else { "remote.errPairLost" }))
        };
        let sec = tokio::select! { () = cancel.cancelled() => Err(pair_msg(PairError::Cancelled)), r = dialed => r };
        let sec = match sec { Ok(s) => s, Err(e) => { self.end_pair(turn); let _ = first.send(Err(e)); return; } };

        let (say, answer) = oneshot::channel();
        let first = Mutex::new(Some(first));
        let tell_first = |r: Result<()>| { let tx = first.lock().unwrap_or_else(PoisonError::into_inner).take(); let had = tx.is_some(); if let Some(tx) = tx { let _ = tx.send(r); } had };
        let show = |digits: String, name: String| {
            if let Some(p) = self.lock().pair.as_mut().filter(|p| p.turn == turn) { (p.view.step, p.view.code, p.view.peer_name, p.answer) = (PairStep::Compare, digits, name, Some(say)); }
            self.touch();
            tell_first(Ok(())); // Fertig, sobald die Ziffern dastehen; alles Weitere hängt an zwei Menschen
        };
        let my_name = self.device_name();
        match run_joiner(sec.stream, me.id, &my_name, &i, cancel, show, answer).await {
            Ok(p) => { self.adopt(p, &i, turn); tell_first(Ok(())); }
            Err(e) => {
                let current = self.end_pair(turn);
                if !tell_first(Err(pair_msg(e))) && current && e != PairError::Cancelled { self.toast(pair_msg(e).msg); }
            }
        }
    }
    fn end_pair(&self, turn: u64) -> bool {
        let mut s = self.lock();
        let current = s.pair.as_ref().is_some_and(|p| p.turn == turn);
        if current { s.pair = None; }
        drop(s);
        self.sync();
        self.touch();
        current
    }
    fn cancel_pairing(&self) {
        let p = self.lock().pair.take();
        if let Some(p) = p { p.cancel.cancel(); self.sync(); self.touch(); }
    }
    fn adopt(&self, p: Paired, i: &Invitation, turn: u64) {
        let (id, key, now) = (i.peer.to_string(), i.peer.key(), now_ms());
        // Wer im letzten Augenblick abbricht, während drüben schon gespeichert ist, hat trotzdem gekoppelt; trennen kann er danach
        if self.dead.is_cancelled() || self.lock().file.peers.iter().any(|r| r.id != id && r.key() == key) { self.end_pair(turn); return; }
        self.drop_far(&key);
        {
            let mut s = self.lock();
            let old = s.file.peers.iter().position(|r| r.id == id).map(|i| s.file.peers.remove(i)).unwrap_or_default();
            let origin = i.proxy.origin().to_owned();
            if let Some(c) = s.pair.as_ref().filter(|p| p.turn == turn).and_then(|p| p.code.clone()) { s.file.codes.insert(origin.clone(), c); }
            s.file.partings.retain(|p| p.id != id); // Nach dem neuen Anfang gibt es über das alte Ende nichts mehr zu sagen
            s.file.peers.push(Rec { id, name: old.name, color: old.color, system: old.system, their_name: p.name, proxy: origin, since: now, last_seen: now, pairing: i.invite.clone(), pending: p.pending.then_some(now), ..Rec::default() });
            self.start_far(&mut s, i.peer, Arc::default());
        }
        self.flush();
        self.end_pair(turn);
    }
    fn device_name(&self) -> String {
        let own = self.lock().file.device_name.clone();
        [own, clean_name(&self.default_name)].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| "Werkbank".into())
    }

    /* ---------------------------------------------------------------- Aufrufe */

    async fn ask(&self, key: &str, method: &str, r: &Route, args: &[Value]) -> Result<Value> {
        let f = self.far(key)?;
        if r.right == Level::Work && f.peer.granted().is_some_and(|g| g.level == Level::View) { return Err(Fail::new("remote.errRight")); }
        let args = routes::args_for(r, args, key).map_err(|_| Fail::new("remote.errFailed"))?;
        let v = f.peer.call(method, args).await?;
        let Some(shape) = &r.result else { return Ok(Value::Null) };
        if matches!(shape, Shape::Reply(_)) && v["ok"] == false { return Err(read_msg(&v["error"]).unwrap_or_else(|| Msg::new("remote.errFailed")).into()); }
        routes::tag(shape, key, v).ok_or_else(|| Fail::new("remote.errFailed"))
    }
    async fn call(&self, method: &str, mut args: Vec<Value>) -> Result<Value> {
        let r = routes::route(method).ok_or_else(|| Fail::new("remote.errNotHere"))?;
        let at = routes::peers_in(r, &args);
        let (to, how) = match r.to {
            To::One => {
                let [key] = &at[..] else { return Err(Fail::new(if at.is_empty() { "remote.errFailed" } else { "remote.errMixed" })) };
                if r.view {
                    self.set_look(&args)?;
                    if let Some(p) = args.get_mut(1).and_then(Value::as_object_mut) { for k in ["hue", "pinned", "hidden"] { p.remove(k); } if p.is_empty() { return Ok(Value::Null); } }
                }
                return self.ask(key, method, r, &args).await;
            }
            To::Named(how) => (at, how),
            To::All(how) => (self.lock().fars.values().filter(|f| f.peer.connected() && routes::needs(method).is_none_or(|n| f.peer.can().iter().any(|c| c == n))).map(|f| f.key.clone()).collect(), how),
        };
        let slow = || Err(Fail::new("remote.errSlow"));
        let all = join_all(to.iter().map(|key| async { timeout(SPREAD, self.ask(key, method, r, &args)).await.unwrap_or_else(|_| slow()) })).await;
        let (good, bad): (Vec<_>, Vec<_>) = all.into_iter().partition(Result::is_ok);
        if matches!(r.to, To::Named(_)) {
            let mut bad = bad.into_iter().filter_map(Result::err);
            // Ging gar nichts, ist es ein Fehler. Ging ein Teil, steht der Rest in der Meldung
            if good.is_empty() && let Some(e) = bad.next() { return Err(e); }
            for e in bad { self.toast(e.msg); }
        }
        Ok(routes::join(how, good.into_iter().flatten().collect()))
    }
    /// Farbe, Anheften, Ausblenden: bleibt auf diesem Gerät
    fn set_look(&self, args: &[Value]) -> Result<()> {
        let (Some(id), Some(p)) = (args.first().and_then(Value::as_str), args.get(1).and_then(Value::as_object)) else { return Err(Fail::new("remote.errFailed")) };
        if !["hue", "pinned", "hidden"].iter().any(|k| p.contains_key(*k)) { return Ok(()); }
        let mut s = self.lock();
        let l = s.file.looks.entry(id.to_owned()).or_default();
        if let Some(h) = p.get("hue") { l.hue = h.as_u64().filter(|h| *h < 12).map(|h| h as u8); }
        if let Some(b) = p.get("pinned").and_then(Value::as_bool) { l.pinned = b; }
        if let Some(b) = p.get("hidden").and_then(Value::as_bool) { l.hidden = b; }
        if *l == Look::default() { s.file.looks.remove(id); }
        drop(s);
        self.save(Duration::from_millis(400));
        self.touch();
        Ok(())
    }
    /// Gegenstelle zu einer Kennung, wenn man dort arbeiten darf
    fn workplace(&self, id: &str) -> Result<Arc<Far>> {
        let f = self.far(peer_of(id))?;
        if f.peer.granted().is_some_and(|g| g.level == Level::View) { return Err(Fail::new("remote.errRight")); }
        Ok(f)
    }
    fn close(&self) {
        if self.dead.is_cancelled() { return; }
        self.cancel_pairing();
        self.flush_states();
        self.dead.cancel();
        let mut s = self.lock();
        s.on = false;
        for l in s.relays.drain() { l.1.relay.close(); }
        let fars: Vec<_> = s.fars.drain().map(|f| f.1).collect();
        let due = s.save_at.is_some();
        drop(s);
        for f in fars { f.peer.close(); }
        if due { self.flush(); }
    }
}
fn pair_msg(e: PairError) -> Fail {
    Fail::new(match e {
        PairError::Broken => "remote.errLinkBroken", PairError::TooNew => "remote.errLinkTooNew", PairError::Own => "remote.errLinkOwn", PairError::Expired => "remote.errLinkExpired", PairError::Spent => "remote.errLinkUsed",
        PairError::BadProof => "remote.errPairProof", PairError::CodeMismatch => "remote.errPairDiffers", PairError::Cancelled => "remote.errPairCancelled", PairError::Declined => "remote.errPairDeclined", PairError::Time => "remote.errPairTime",
        PairError::Gone | PairError::Protocol => "remote.errPairLost",
    })
}

impl RelayEvents for Core {
    fn status(&self, relay: &Arc<Relay>) {
        let there = match relay.status() { RelayStatus::Connected => None, RelayStatus::Connecting => Some(There::Unknown), RelayStatus::Offline => Some(There::No) };
        // Was der Proxy vor einer neuen Anmeldung behauptet hat, müsste er jetzt noch einmal sagen
        for (_, p, _) in self.at_relay(relay) { p.refuse(false); if let Some(t) = there.or(p.doubted().then_some(There::Unknown)) { p.there(t); } }
        self.touch();
    }
    fn roster(&self, relay: &Arc<Relay>, there: &HashSet<DeviceId>) {
        // Eine ungewisse Kopplung steht drüben vielleicht noch gar nicht auf der Liste: trotzdem versuchen, nur so klärt sie sich
        for (id, p, pending) in self.at_relay(relay) { let yes = pending || there.contains(&id); p.refuse(!yes); p.there(if yes { There::Yes } else { There::No }); }
        let mut s = self.lock();
        let url = relay.proxy.origin();
        if !relay.settled() || !s.relays.get(url).is_some_and(|l| Arc::ptr_eq(&l.relay, relay)) || !s.file.farewell.iter().any(|x| x == url) { return; }
        s.file.farewell.retain(|x| x != url); // Jetzt weiß es der Proxy, und er richtet es aus
        s.file.partings.retain(|p| p.proxy != url);
        drop(s);
        self.save(Duration::from_millis(400));
        self.sync();
    }
    fn wanted(&self, relay: &Arc<Relay>) -> bool { self.at_relay(relay).iter().any(|x| x.1.wanted()) }
    fn presence(&self, relay: &Arc<Relay>, id: DeviceId, there: bool) {
        for (x, p, pending) in self.at_relay(relay) { if x == id { let yes = pending || there; p.refuse(!yes); p.there(if yes { There::Yes } else { There::No }); } }
    }
    /// Es gilt nur mit ihrer Unterschrift, sonst könnte der Proxy allein jede Kopplung aufheben. Ohne sie (ältere App, lügender Proxy) bleibt alles stehen, und dieses Gerät sieht selten
    /// nach, ob es stimmt. Quittiert wird das nicht: So sagt es der Proxy nach jedem Verbinden wieder, und niemand muss es sich merken.
    fn removed(&self, relay: &Arc<Relay>, id: DeviceId, proof: Option<&str>) -> bool {
        let proven = {
            let s = self.lock();
            let Some(r) = s.file.peers.iter().find(|r| r.id == id.to_string() && r.proxy == relay.proxy.origin() && !r.removed) else { return true };
            DeviceId::parse(&s.file.id).zip(proof).is_some_and(|(me, p)| proves(p, id, me, &r.pairing, r.since))
        };
        if proven { return self.gone(id); }
        // Eine ungewisse Kopplung klärt sich von selbst, siehe `roster`
        for (x, p, pending) in self.at_relay(relay) { if x == id && !pending { p.refuse(true); p.there(There::Doubted); } }
        self.touch();
        false
    }
}

/// Was eine Gegenstelle vom Hub braucht
struct Desk { core: Weak<Core>, id: DeviceId, key: String }
impl Desk {
    /// Mit den Kennungen, die hier gelten
    fn here(&self, t: TermInfo) -> TermInfo { TermInfo { id: with_peer(&self.key, &t.id), session_id: with_peer(&self.key, &t.session_id), project_id: with_peer(&self.key, &t.project_id), ..t } }
    fn relay(&self) -> Option<Arc<Relay>> { let c = self.core.upgrade()?; let s = c.lock(); let r = s.file.peers.iter().find(|r| r.key() == self.key)?; Some(s.relays.get(&r.proxy)?.relay.clone()) }
    fn rec<T>(&self, f: impl FnOnce(&mut Rec) -> T) -> Option<T> { let c = self.core.upgrade()?; let mut s = c.lock(); s.file.peers.iter_mut().find(|r| r.key() == self.key && !r.removed).map(f) }
}
impl Owner for Desk {
    fn dial(&self) -> Later<std::result::Result<Wire, DialError>> {
        let with = self.core.upgrade().and_then(|c| { let s = c.lock(); let r = s.file.peers.iter().find(|r| r.key() == self.key)?; Some((s.relays.get(&r.proxy)?.relay.clone(), s.me.clone()?)) });
        let id = self.id;
        Box::pin(async move {
            let (relay, me) = with.filter(|(r, _)| r.status() == RelayStatus::Connected).ok_or(DialError::NoLogin)?;
            let line = relay.dial(id).await.map_err(DialError::Relay)?;
            let route = Some(line.route);
            let sec = secure(line, &me, id).await.map_err(DialError::Tunnel)?;
            Ok(Wire { io: Box::new(sec.stream), route })
        })
    }
    fn name(&self) -> String { self.rec(|r| r.title()).unwrap_or_else(|| self.key.clone()) }
    fn change(&self) {
        let Some(c) = self.core.upgrade() else { return };
        let Ok(f) = c.far(&self.key) else { return };
        let (granted, seen, up) = (f.peer.granted().map(|g| (g.projects, g.level)), f.peer.last_seen(), f.peer.connected());
        let news = self.rec(|r| {
            let news = r.granted != granted || (up && r.pending.is_some());
            if up { r.pending = None; } // Sie ist da und will uns: Die Kopplung gilt
            r.last_seen = r.last_seen.max(seen);
            r.granted = granted;
            news
        });
        c.save(Duration::from_secs(if news == Some(true) { 0 } else { 60 }));
        c.touch();
    }
    fn hello(&self, name: &str, version: &str, system: Option<&str>) {
        let Some(c) = self.core.upgrade() else { return };
        let (name, version) = (clean_name(name), clean_name(version));
        let system = system.map(|s| ["linux", "darwin"].into_iter().find(|x| *x == s).unwrap_or("win32"));
        let new = self.rec(|r| {
            let new = (!name.is_empty() && r.their_name != name) || r.version != version || system.is_some_and(|s| r.system != s);
            if !name.is_empty() { r.their_name = name; }
            if let Some(s) = system { r.system = s.into(); }
            r.version = version;
            new
        });
        if new == Some(true) { c.save(Duration::from_millis(400)); c.touch(); }
    }
    fn term(&self, t: TermInfo) { if let Some(c) = self.core.upgrade() { c.tell(Ev::Term(self.here(t))); } }
    fn terms(&self, all: Vec<TermInfo>) { if let Some(c) = self.core.upgrade() { c.tell(Ev::Terms(self.key.clone(), all.into_iter().map(|t| self.here(t)).collect())); } }
    fn exit(&self, e: TermExit) {
        let Some(c) = self.core.upgrade() else { return };
        c.tell(Ev::Exit(TermExit { pty_id: with_peer(&self.key, &e.pty_id), session_id: with_peer(&self.key, &e.session_id), ..e }));
    }
    fn failed(&self, e: DialError) {
        let Some(c) = self.core.upgrade() else { return };
        let Some((pending, name)) = self.rec(|r| (r.pending, r.title())) else { return };
        let no = e == DialError::Tunnel(TunnelError::Refused);
        match pending {
            Some(since) if no || (e == DialError::Relay(RelayError::NotPaired) && now_ms() - since > PENDING_MS) => { c.erase(self.id); c.toast(Msg::with("remote.statusPairUndone", "name", name)); }
            None if no => { c.gone(self.id); }
            _ => {}
        }
    }
    fn forgotten(&self) {
        let Some(c) = self.core.upgrade() else { return };
        let Ok(f) = c.far(&self.key) else { return };
        let v = c.view_of(&self.key);
        *f.told.lock().unwrap_or_else(PoisonError::into_inner) = v.clone();
        drop(f.peer.input("viewing", v));
        for (id, (cols, rows)) in f.peer.shown_sizes() { f.peer.resize(&id, cols, rows); }
    }
    fn unsent(&self, lost: Vec<(String, String, u64)>, why: Msg) {
        let Some(c) = self.core.upgrade() else { return };
        for (pty, text, chars) in lost { c.tell(Ev::Unsent(Unsent { pty_id: with_peer(&self.key, &pty), text, chars, why: why.clone() })); }
    }
    fn wanted(&self) { if let Some(r) = self.relay() { r.nudge(); } }
    fn doubt(&self) { if let Some(r) = self.relay() { r.probe(); } }
}

/// Geht der letzte Hub, geht alles mit ihm
struct Handle(Arc<Core>);
impl Drop for Handle { fn drop(&mut self) { self.0.close(); } }
/// Billig zu kopieren; alle Kopien sind derselbe. Fällt die letzte weg, wirkt das wie [`Hub::close`].
#[derive(Clone)]
pub struct Hub(Arc<Handle>);

impl Hub {
    /// Lädt Gespeichertes, ohne Netz und ohne den Schlüssel des Geräts anzufassen: Der letzte Stand steht sofort da.
    pub fn new(o: Options) -> Result<Self> {
        let failed = |e: std::io::Error| Fail::from(Msg::Text(e.to_string()));
        let store = Store::new(&o.dir, &o.vault_key).map_err(failed)?;
        let mut file: Saved = match store.read(FILE).map_err(failed)?.map(|b| serde_json::from_slice(&b)) {
            Some(Ok(f)) => f,
            Some(Err(_)) => { store.aside(FILE).map_err(failed)?; Saved::default() } // entschlüsselt, aber nicht zu verstehen: aufheben, nicht überschreiben
            None => Saved::default(),
        };
        file.v = VERSION;
        file.codes.retain(|proxy, code| o.standard.own(proxy, code).is_some());
        let mut keys = HashSet::new();
        file.peers.retain(|r| DeviceId::parse(&r.id).is_some() && Proxy::parse(&r.proxy).is_some() && keys.insert(r.key().to_owned()));
        let (bus, mut rx) = mpsc::channel(10_000);
        let events = o.events;
        std::thread::Builder::new().name("werkbank-meldungen".into()).spawn(move || while let Some(e) = rx.blocking_recv() {
            match e { Ev::Changed => events.changed(), Ev::Message(k, m) => events.message(k, m), Ev::Term(t) => events.term(t), Ev::Terms(peer, all) => events.terms(&peer, all), Ev::Exit(e) => events.exit(e), Ev::Unsent(u) => events.unsent(u) }
        }).map_err(failed)?;
        let core = Arc::new_cyclic(|me| Core {
            me: me.clone(), rt: o.runtime, signer: o.signer, net: Arc::new(Net::new(o.tls)), times: o.times, standard: o.standard, default_name: o.device_name, store, disk: Mutex::new(()), mixer: Mutex::default(), bus, touched: AtomicBool::new(false),
            dirty: Notify::new(), rising: AtomicBool::new(false), again: Notify::new(), vault: tokio::sync::Mutex::new(()), dead: CancellationToken::new(),
            s: Mutex::new(Inner { file, me: None, on: false, paused: false, relays: HashMap::new(), fars: HashMap::new(), pair: None, turn: 0, shown: Shown::default(), told: vec![], save_at: None, unsaved: 0 }),
        });
        {
            let mut s = core.lock();
            let ids: Vec<DeviceId> = s.file.peers.iter().filter(|r| !r.removed).filter_map(|r| DeviceId::parse(&r.id)).collect();
            for id in ids {
                let kept = core.store.read(&state_file(&id.key())).ok().flatten().and_then(|b| serde_json::from_slice::<State>(&b).ok()).unwrap_or_default();
                core.start_far(&mut s, id, Arc::new(kept));
            }
        }
        core.rt.spawn(Core::keep_saving(core.me.clone(), core.dead.clone()));
        Ok(Self(Arc::new(Handle(core))))
    }
    fn core(&self) -> &Arc<Core> { &self.0.0 }
    /// Verbindet. Ohne Kopplung geht nichts nach außen.
    pub fn start(&self) {
        let c = self.core();
        let fars: Vec<_> = { let mut s = c.lock(); if std::mem::replace(&mut s.on, true) { return; } s.fars.values().cloned().collect() };
        for f in fars { f.peer.there(There::Unknown); }
        c.sync();
    }
    /// Legt sauber auf und sichert den Stand; `resume` macht weiter. Für iOS, wenn die Restzeit im Hintergrund abläuft. Kehrt zurück, sobald alles auf der Platte ist, also nicht vom Hauptthread aus rufen.
    pub fn pause(&self) {
        let c = self.core();
        let (relays, fars) = { let mut s = c.lock(); s.paused = true; (s.relays.values().map(|l| l.relay.clone()).collect::<Vec<_>>(), s.fars.values().cloned().collect::<Vec<_>>()) };
        for f in fars { f.peer.pause(true); }
        for r in relays { r.pause(true); }
        if c.lock().save_at.is_some() { c.flush(); }
        c.flush_states();
    }
    /// Zurück im Vordergrund: sofort wählen, Bestehendes prüfen
    pub fn resume(&self) {
        let c = self.core();
        let (was, relays, fars) = { let mut s = c.lock(); (std::mem::replace(&mut s.paused, false), s.relays.values().map(|l| l.relay.clone()).collect::<Vec<_>>(), s.fars.values().cloned().collect::<Vec<_>>()) };
        if was {
            for f in fars { f.peer.there(There::Unknown); f.peer.pause(false); }
            for r in relays { r.pause(false); }
        } else { for r in relays { r.wake_up(); } for f in fars { f.peer.check(); } }
        c.again.notify_one();
    }
    /// Weiß seit dem letzten `start` oder `resume` jede Kopplung, woran sie ist? Also: Ihre Leitung steht und der erste Stand ist da, oder ihr Proxy ist erreicht und sagt, sie ist nicht
    /// da, oder es bessert sich ohne den Menschen nichts (aufgehoben, andere Version, Zugangscode fehlt). Solange nur der Proxy nicht erreichbar ist: false. Der Status taugt dafür nicht, er bleibt
    /// nach einem Abriss ein paar Sekunden auf Connected.
    pub fn settled(&self) -> bool {
        let s = self.core().lock();
        s.file.peers.iter().filter(|r| !r.removed).all(|r| {
            let (Some(f), Some(l)) = (s.fars.get(r.key()), s.relays.get(&r.proxy)) else { return false };
            f.peer.standing() || l.relay.fault().is_some_and(Fault::slow) || (l.relay.status() == RelayStatus::Connected && f.peer.refused())
        })
    }
    /// Anderes Netz: Leitungen, die am alten hingen, enden sofort und werden neu gewählt
    pub fn network_changed(&self) { if !self.core().lock().paused { self.resume(); } }
    /// Endgültig, danach ist der Hub tot
    pub fn close(&self) { self.core().close(); }

    /// Der gemischte Stand aller Gegenstellen
    pub fn state(&self) -> Arc<State> {
        let c = self.core();
        let mut mixer = c.mixer.lock().unwrap_or_else(PoisonError::into_inner);
        let s = c.lock();
        let parts: Vec<Part> = s.file.peers.iter().filter_map(|r| {
            let p = &s.fars.get(r.key())?.peer;
            Some(Part { whose: Whose { key: r.key().to_owned(), id: r.id.clone(), off: p.status() != PeerStatus::Connected, level: p.granted().map(|g| g.level) }, state: p.state() })
        }).collect();
        let looks = s.file.looks.clone();
        drop(s);
        mixer.mix(&parts, &looks)
    }
    pub fn peers(&self) -> Vec<PeerInfo> {
        let s = self.core().lock();
        s.file.peers.iter().map(|r| {
            let (p, relay) = (s.fars.get(r.key()).map(|f| &f.peer), s.relays.get(&r.proxy).map(|l| &l.relay).filter(|_| !r.removed));
            let status = if r.removed { PeerStatus::Removed } else { p.map_or(PeerStatus::Offline, |p| p.status()) };
            PeerInfo {
                id: r.id.clone(), key: r.key().to_owned(), name: r.title(), color: r.color.clone(), status, said_removed: !matches!(status, PeerStatus::Removed | PeerStatus::Connected) && p.is_some_and(|p| p.doubted()),
                since: r.since, last_seen: p.map_or(0, |p| p.last_seen()).max(r.last_seen), proxy: r.proxy.clone(), proxy_error: relay.and_then(|r| r.error()),
                proxy_locked: relay.is_some_and(|r| r.fault().is_some_and(Fault::code)), granted: p.and_then(|p| p.granted()), can: p.map_or_else(Vec::new, |p| p.can()), version: r.version.clone(), os: Os::of(&r.system), indexing: p.map_or(1.0, |p| p.indexing()),
            }
        }).collect()
    }
    pub fn pairing(&self) -> Option<Pairing> { self.core().lock().pair.as_ref().map(|p| p.view.clone()) }
    pub fn device(&self) -> DeviceInfo { DeviceInfo { name: self.core().device_name(), id: self.core().lock().file.id.clone() } }

    /// Form und Proxy, ohne Netz. Fehler: `remote.errLinkBroken`, `errLinkTooNew`, `errLinkOwn`, `errAlready`, `errSameKey`
    pub fn check_link(&self, link: &str) -> Result<LinkInfo> { self.core().check(link).map(|i| LinkInfo { proxy: i.proxy.host().to_owned(), peer: i.peer.key(), has_code: !i.code.is_empty() }) }
    /// Tritt bei. Fertig, sobald die Ziffern in [`Hub::pairing`] stehen; alles Weitere hängt an zwei Menschen und kommt als `changed` und `message`.
    pub async fn join(&self, link: &str) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.core().rt.spawn(self.core().clone().pair_up(link.to_owned(), tx));
        rx.await.unwrap_or_else(|_| Err(pair_msg(PairError::Cancelled)))
    }
    /// Antwort auf den Zahlenvergleich
    pub fn confirm(&self, same: bool) {
        let mut s = self.core().lock();
        let Some(p) = s.pair.as_mut() else { return };
        let Some(a) = p.answer.take() else { return };
        if same { p.view.step = PairStep::WaitForOther; }
        drop(s);
        let _ = a.send(same);
        self.core().touch();
    }
    pub fn cancel_pairing(&self) { self.core().cancel_pairing(); }
    /// '' nimmt eigenen Namen oder Farbe wieder weg
    pub fn update_peer(&self, id: &str, name: Option<&str>, color: Option<&str>) {
        let mut s = self.core().lock();
        let Some(r) = s.file.peers.iter_mut().find(|r| r.id == id) else { return };
        if let Some(n) = name { r.name = clean_name(n); }
        if let Some(c) = color && (c.is_empty() || c.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))) { r.color = c.to_owned(); }
        drop(s);
        self.core().save(Duration::from_millis(400));
        self.core().touch();
    }
    /// Trennt für beide Seiten. Ist die andere gerade weg, richtet der Proxy es aus.
    pub fn remove_peer(&self, id: &str) { if let Some(id) = DeviceId::parse(id) { self.core().erase(id); } }
    /// Gilt ab der nächsten Kopplung
    pub fn set_device_name(&self, name: &str) -> Result<()> {
        let name = clean_name(name);
        if name.is_empty() { return Err(Fail::new("remote.errNameEmpty")); }
        self.core().lock().file.device_name = name;
        self.core().save(Duration::from_millis(400));
        self.core().touch();
        Ok(())
    }
    /// Zugangscode für diesen Proxy; '' entfernt ihn. Am Standardproxy geht es danach mit dem mitgelieferten weiter, und wer den selbst eintippt, meint dasselbe
    pub fn set_proxy_code(&self, proxy: &str, code: &str) -> Result<()> {
        let p = Proxy::parse(proxy).ok_or_else(|| Fail::new("remote.errProxyAddress"))?;
        if !code.is_empty() && !is_access_code(code) { return Err(Fail::new("remote.errProxyCode")); }
        let c = self.core();
        { let mut s = c.lock(); match c.standard.own(p.origin(), code) { None => s.file.codes.remove(p.origin()), Some(own) => s.file.codes.insert(p.origin().to_owned(), own) }; }
        c.flush();
        c.sync();
        c.touch();
        Ok(())
    }

    /// Ruft eine Methode aus `routes.ts` dort auf, wo ihre Kennungen hingehören, etwa `call("openSession", json!([{"sessionId": id, "cols": 80, "rows": 24}]))`.
    /// Argumente und Antwort haben dieselbe Form wie in `api.ts`; `{ok: false, error}` kommt als Fehler. Wiederholt wird nie.
    pub async fn call(&self, method: &str, args: Value) -> Result<Value> {
        let Value::Array(args) = args else { return Err(Fail::new("remote.errFailed")) };
        self.core().call(method, args).await
    }

    /// Tippt in genau der Reihenfolge der Aufrufe
    pub fn write(&self, pty: &str, data: &str) -> Receipt {
        let c = self.core();
        Receipt(c.workplace(pty).map(|f| f.peer.write(bare(pty), data)).or_else(|why| {
            // Nur ansehen erlaubt: Auch das bleibt nicht still
            if let Ok(f) = c.far(peer_of(pty)) { return Ok(f.peer.miss(bare(pty), data, why)); }
            if !data.is_empty() { c.tell(Ev::Unsent(Unsent { pty_id: pty.into(), text: String::new(), chars: data.chars().count() as u64, why: why.msg.clone() })); }
            Err(why)
        }))
    }
    /// Gibt einem Claude-Terminal einen Auftrag: roher Text, ohne Enter. Leer schickt ab, was dort schon steht. Ist eine Freigabe oder Rückfrage offen, geschieht nichts (`remote.errAsks`);
    /// das Enter bestätigte sie sonst. Läuft höchstens einmal, auch wenn die Leitung reißt. `Err` heißt „nichts geschrieben“, nur `remote.errLost` heißt „niemand weiß es“.
    /// Nichts davon kommt noch einmal über [`Events::unsent`]. In eine Shell gehört das nicht: Dort gibt es keine Freigabe, und [`Hub::write`] genügt.
    pub async fn submit(&self, pty: &str, text: &str) -> Result<Submitted> {
        let f = self.core().workplace(pty)?;
        f.peer.submit(bare(pty), text).await
    }
    /// Beantwortet die offene Frage in diesem Terminal, etwa mit „1“ oder Enter. Anders als bei [`Hub::write`] geht die Antwort nur hinaus, solange die Leitung steht, auf der das jetzige Bild kam, also
    /// nach [`TermSink::caught_up`] und bis zum nächsten Abriss; abhängen darf man danach. Eingereiht ist sie nach dem ersten Poll, hinter allem vorher Getippten.
    /// `Ok(wann)`: Der PC hat sie geschrieben, `wann` wurde seine Quittung hier gelesen. `Err` heißt „nicht angekommen“, nur `remote.errLost` heißt „niemand weiß es“. Eine Werkbank bis 1.1.x sagt nicht,
    /// wenn sie etwas nicht angenommen hat. Nichts davon kommt über [`Events::unsent`]. Wer den Aufruf fallen lässt, nimmt die Antwort zurück, solange sie nicht hinaus ist: Er gehört in einen eigenen Task.
    /// seen: [`Hub::asked`] in dem Augenblick, in dem der Mensch die Taste drückte. `remote.errAsked`: Dort steht inzwischen eine andere Frage oder keine mehr, etwa weil jemand an einem zweiten Gerät geantwortet hat.
    pub async fn answer(&self, pty: &str, data: &str, seen: &str) -> Result<tokio::time::Instant> {
        let f = self.core().workplace(pty)?;
        f.peer.answer(bare(pty), data, seen).await
    }
    /// Marke der Frage, die in diesem Terminal gerade zu sehen ist. '' = keine, oder die Werkbank dort ist älter als 1.3
    pub fn asked(&self, pty: &str) -> String { self.core().far(peer_of(pty)).map(|f| f.peer.asked(bare(pty))).unwrap_or_default() }
    /// Einmal zum PC dieses Terminals und zurück, nur auf der Leitung, die jetzt steht. Danach ist meist auch die Ausgabe da, die er vorher schon abgeschickt hatte
    pub async fn echo(&self, pty: &str) -> Result<()> {
        let f = self.core().far(peer_of(pty))?;
        f.peer.echo().await
    }
    /// Bestimmt die Größe des Terminals für alle
    pub fn resize(&self, pty: &str, cols: u16, rows: u16) { if let Ok(f) = self.core().far(peer_of(pty)) { f.peer.resize(bare(pty), cols.min(2000), rows.min(2000)); } }
    /// Welche Terminals gerade zu sehen sind und welche Sitzung den Blick hat ('' = keine)
    pub fn viewing(&self, ptys: &[String], session: &str) {
        let c = self.core();
        let fars: Vec<_> = { let mut s = c.lock(); s.shown = Shown { ptys: ptys.to_vec(), session: session.to_owned() }; s.fars.values().cloned().collect() };
        for f in fars {
            let (v, mut told) = (c.view_of(&f.key), f.told.lock().unwrap_or_else(PoisonError::into_inner));
            if *told != v { *told = v.clone(); drop(f.peer.input("viewing", v)); }
        }
    }
    /// Sieht einem Terminal zu, auch über Abrisse hinweg. resume = der Bildschirm zeigt noch, was bis zum letzten Abhängen kam: Innerhalb einer Minute kommt dann nur Neues.
    pub fn attach(&self, pty: &str, sink: Arc<dyn TermSink>, resume: bool) -> Attachment {
        let Ok(f) = self.core().far(peer_of(pty)) else {
            self.core().rt.spawn_blocking(move || { sink.away(); sink.unseen(); });
            return Attachment(CancellationToken::new());
        };
        Attachment(f.peer.attach(bare(pty), sink, resume))
    }

    /// Datei zu einem Asset, seinem Vorschaubild oder einer Aufnahme (`rel` = Pfad darin). range wie im HTTP-Kopf, etwa `bytes=0-999`.
    pub async fn file(&self, kind: FileKind, id: &str, rel: Option<&str>, range: Option<&str>) -> Result<FarFile> {
        let d = self.core().far(peer_of(id))?.peer.file(kind, bare(id), rel, range).await?;
        Ok(FarFile { status: d.status, content_type: d.content_type, length: d.length, content_range: d.content_range, body: d.body })
    }
    /// Lädt `size` Byte ins Projekt hoch und liefert den Pfad drüben. progress bekommt, wie viel schon draußen ist.
    pub async fn upload(&self, project: &str, name: &str, size: u64, body: impl AsyncRead + Send + Unpin + 'static, progress: impl FnMut(u64) + Send + 'static) -> Result<String> {
        self.core().workplace(project)?.peer.upload(bare(project), &safe_name(name), size, body, progress).await
    }
    /// Strom zu einer laufenden Web-App. Nur Ports, die im Stand der Gegenstelle als App stehen. Er steht sofort, das erste Lesen wartet auf die App; hebt sie nicht ab, scheitert es mit
    /// `ConnectionRefused`.
    pub async fn tcp(&self, project: &str, port: u16) -> Result<Tunnel> {
        let f = self.core().workplace(project)?;
        if f.peer.connected() && !f.peer.state().apps.iter().any(|a| a.port == port) { return Err(Fail::new("remote.errAppGone")); }
        Ok(Tunnel(f.peer.tcp(port).await?))
    }
}
