//! HTTP/2 im Tunnel, der gemeinsame Unterbau von `client.rs`: Sitzung, Zeilen, ganze Inhalte, halbe Zeichen. Gegenstück zu `wire.ts`.
use std::{future::poll_fn, io, pin::Pin, sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, AtomicU64, Ordering}}, task::{Context, Poll}, time::Duration};

use bytes::{Buf, Bytes, BytesMut};
use h2::{Ping, PingPong, RecvStream, SendStream, client::{ResponseFuture, SendRequest}};
use http::{Request, Response};
use serde_json::Value;
use tokio::{io::{AsyncRead, AsyncWrite, ReadBuf}, sync::Notify, time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout}};
use tokio_util::sync::CancellationToken;

use crate::{client::Since, net::{Io, Route}};

/// So viel darf je Strom unterwegs sein
const WINDOW: u32 = 256 * 1024;
/// Ein Strom, den gerade niemand abnimmt (ein angehaltenes Video), belegt sein Fenster auch auf der ganzen Leitung: `h2` gibt beide nur gemeinsam frei. Wäre die Leitung so eng
/// wie am Desktop (384 KB), stünden nach zwei solchen Strömen die Terminals. Darum reicht sie für alle zugleich; gebremst wird je Strom.
const LINE_WINDOW: u32 = 300 * WINDOW + 384 * 1024;
/// Wir melden uns alle BEAT; bleibt es länger als DEAD ganz still, ist die Leitung tot, auch wenn es noch niemand gemerkt hat
const BEAT: Duration = Duration::from_secs(5);
const DEAD: Duration = Duration::from_secs(16);
/// So schnell muss eine Leitung antworten, von der man nach einem Netzwechsel oder nach der Rückkehr in den Vordergrund nicht weiß, ob sie noch lebt
const PROBE: Duration = Duration::from_secs(4);

/// Die Leitung ist weg, mittendrin oder schon vorher
#[derive(Debug)]
pub(crate) struct Torn;
impl From<h2::Error> for Torn { fn from(_: h2::Error) -> Self { Self } }

/// Eine bewiesene, verschlüsselte Leitung zur Gegenstelle
pub(crate) struct Wire { pub io: Box<dyn Io>, pub route: Option<Route> }

struct Counted { io: Box<dyn Io>, heard: Arc<Heard> }
/// Was von drüben kam: wie viel und wann zuletzt
struct Heard { bytes: AtomicU64, at: Mutex<Since> }
impl AsyncRead for Counted {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let was = buf.filled().len();
        let r = Pin::new(&mut self.io).poll_read(cx, buf);
        let n = (buf.filled().len() - was) as u64;
        if n > 0 { self.heard.bytes.fetch_add(n, Ordering::Relaxed); *self.heard.at.lock().unwrap_or_else(PoisonError::into_inner) = Since::now(); }
        r
    }
}
impl AsyncWrite for Counted {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> { Pin::new(&mut self.io).poll_write(cx, b) }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.io).poll_flush(cx) }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.io).poll_shutdown(cx) }
}

/// Eine HTTP/2-Sitzung. Endet mit `end`, von welcher Seite auch immer.
pub(crate) struct Session { send: SendRequest<Bytes>, pub end: CancellationToken, /** Die Werkbank drüben schickt Aufträge selbst ab und prüft dabei, ob eine Frage offen ist */ pub submits: AtomicBool, route: Option<Route>, probe: Notify, heard: Arc<Heard> }
impl Session {
    pub async fn open(w: Wire) -> Result<Arc<Self>, Torn> {
        let heard = Arc::new(Heard { bytes: AtomicU64::new(0), at: Mutex::new(Since::now()) });
        let (send, mut conn) = h2::client::Builder::new().initial_window_size(WINDOW).initial_connection_window_size(LINE_WINDOW).enable_push(false).max_header_list_size(32 * 1024)
            .max_send_buffer_size(WINDOW as usize).handshake::<_, Bytes>(Counted { io: w.io, heard: heard.clone() }).await?;
        let pings = conn.ping_pong();
        let s = Arc::new(Self { send, end: CancellationToken::new(), submits: AtomicBool::new(false), route: w.route, probe: Notify::new(), heard });
        let end = s.end.clone();
        tokio::spawn(async move { tokio::select! { () = end.cancelled() => {} _ = conn => end.cancel() } });
        if let Some(p) = pings { tokio::spawn(s.clone().watch(p)); }
        Ok(s)
    }
    /// Vielleicht hat das Gerät jetzt ein anderes Netz: Was am alten hing, endet sofort, der Rest muss rasch antworten
    pub fn check(&self) { if self.route.is_some_and(|r| !r.same()) { self.end.cancel(); } else { self.probe.notify_one(); } }

    /// Da kam zuletzt etwas von drüben
    pub fn heard(&self) -> Since { *self.heard.at.lock().unwrap_or_else(PoisonError::into_inner) }

    async fn watch(self: Arc<Self>, mut pings: PingPong) {
        // Gezählt werden Schläge, nicht Zeit: Stand dieses Gerät selbst eine Weile still, liegt die Antwort vielleicht schon ungelesen da
        let mut beat = interval_at(Instant::now() + BEAT, BEAT);
        beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let (mut last, mut quiet, mut probe) = (0, 0u32, None::<(Instant, u64)>);
        loop {
            let now = || self.heard.bytes.load(Ordering::Relaxed);
            tokio::select! {
                () = self.end.cancelled() => return,
                _ = beat.tick() => {
                    if now() != last { last = now(); quiet = 0; }
                    quiet += 1;
                    if BEAT * quiet > DEAD { return self.end.cancel(); }
                    let _ = pings.send_ping(Ping::opaque());
                }
                () = self.probe.notified() => { probe = probe.or(Some((Instant::now() + PROBE, now()))); let _ = pings.send_ping(Ping::opaque()); }
                () = sleep_until(probe.map_or_else(Instant::now, |p| p.0)), if probe.is_some() => { if probe.is_some_and(|p| p.1 == now()) { return self.end.cancel(); } probe = None; }
                r = poll_fn(|cx| pings.poll_pong(cx)) => if r.is_err() { return self.end.cancel(); }
            }
        }
    }
    /// Schickt den Kopf einer Anfrage. body = es kommt noch Inhalt nach
    pub async fn request(&self, r: Request<()>, body: bool) -> Result<(ResponseFuture, SendStream<Bytes>), Torn> { Ok(self.send.clone().ready().await?.send_request(r, !body)?) }
}

/// Schickt alles, so schnell die andere Seite es abnimmt
pub(crate) async fn push(s: &mut SendStream<Bytes>, mut b: Bytes, end: bool) -> Result<(), Torn> {
    while !b.is_empty() {
        let n = room(s, b.len()).await?;
        let part = b.split_to(n.min(b.len()));
        s.send_data(part, end && b.is_empty())?;
        if end && b.is_empty() { return Ok(()); }
    }
    if end { s.send_data(Bytes::new(), true)?; }
    Ok(())
}
/// Wartet, bis etwas hinausdarf. Kann abgebrochen werden, ohne dass etwas verloren geht.
pub(crate) async fn room(s: &mut SendStream<Bytes>, want: usize) -> Result<usize, Torn> { poll_fn(|cx| poll_room(s, cx, want)).await }
pub(crate) fn poll_room(s: &mut SendStream<Bytes>, cx: &mut Context<'_>, want: usize) -> Poll<Result<usize, Torn>> {
    // Die andere Seite will nichts mehr hören: Das erfährt man sonst erst beim nächsten Schreiben
    if let Poll::Ready(r) = s.poll_reset(cx) { let _ = r; return Poll::Ready(Err(Torn)); }
    s.reserve_capacity(want.min(64 * 1024));
    loop {
        if s.capacity() > 0 { return Poll::Ready(Ok(s.capacity())); }
        match std::task::ready!(s.poll_capacity(cx)) { Some(Ok(0)) => {} Some(Ok(n)) => return Poll::Ready(Ok(n)), Some(Err(_)) | None => return Poll::Ready(Err(Torn)) }
    }
}
/// Das nächste Stück; das Fenster geht sofort wieder auf
pub(crate) async fn pull(s: &mut RecvStream) -> Option<Result<Bytes, Torn>> {
    let r = s.data().await?;
    if let Ok(b) = &r { let _ = s.flow_control().release_capacity(b.len()); }
    Some(r.map_err(Torn::from))
}
/// Kommt so lange kein weiteres Stück, kommt keines mehr. Die Leitung selbst kann dabei leben: Pings beantwortet auch eine Werkbank, die an der Antwort hängt
const IDLE: Duration = Duration::from_secs(90);
/// Alles auf einmal, höchstens max Byte
pub(crate) async fn read_all(r: Response<RecvStream>, max: usize) -> Result<Vec<u8>, Torn> {
    let (mut s, mut out) = (r.into_body(), Vec::new());
    while let Some(b) = timeout(IDLE, pull(&mut s)).await.map_err(|_| Torn)? { out.extend_from_slice(&b?); if out.len() > max { return Err(Torn); } }
    Ok(out)
}

/// Zeilen aus einem Strom. Eine zu lange beendet ihn.
pub(crate) struct Lines { s: RecvStream, buf: BytesMut, seen: usize, max: usize, /** so lange darf bis zum nächsten Stück nichts kommen */ pub idle: Option<Duration> }
impl Lines {
    pub fn new(r: Response<RecvStream>, max: usize) -> Self { Self { s: r.into_body(), buf: BytesMut::new(), seen: 0, max, idle: None } }
    /// None: Der Strom ist zu Ende, wie auch immer
    pub async fn next(&mut self) -> Option<BytesMut> {
        loop {
            if let Some(i) = self.buf[self.seen..].iter().position(|b| *b == b'\n') {
                let line = self.buf.split_to(self.seen + i);
                self.buf.advance(1);
                self.seen = 0;
                return Some(line);
            }
            self.seen = self.buf.len();
            if self.seen > self.max { return None; }
            let more = pull(&mut self.s);
            self.buf.extend_from_slice(&match self.idle { Some(d) => timeout(d, more).await.ok()?, None => more.await }?.ok()?);
        }
    }
}

/// Was gelesenes JSON ungefähr belegt, in Byte und ohne den Inhalt der Texte. Kleines braucht ein Vielfaches seines Texts: Ein Objekt mit einem einzigen Schlüssel belegt einen Knoten
/// für elf, aus sechs Zeichen werden über 600 Byte. Aus erlaubten 64 MB würden sonst Gigabytes, und das Handy beendet die App. Gerechnet wird, bevor irgendetwas gelesen ist,
/// und nur außerhalb von Texten: Eine lange Tabelle in einem Text ist ein einziger Wert.
pub(crate) fn weight(json: &[u8]) -> usize {
    let (mut n, mut quoted, mut all) = (0, false, json.iter());
    while let Some(b) = all.next() {
        n += match b { b'"' => { quoted = !quoted; if quoted { 40 } else { 0 } } b'\\' if quoted => { all.next(); 0 } _ if quoted => 0, b'{' => 650, b'[' => 160, b',' => 70, _ => 0 };
    }
    n
}
/// So schwer darf eine ganze Antwort sein. Die größte echte, ein Gespräch mit 20 000 Beiträgen, wiegt 25 Millionen
pub(crate) const MAX_VALUE: usize = 100_000_000;
/// Liest JSON, das höchstens so viel wiegt. None: zu schwer oder kein JSON
pub(crate) fn read(json: &[u8], max: usize) -> Option<Value> { if weight(json) > max { return None; } serde_json::from_slice(json).ok() }

/* ---------------------------------------------------------------- Halbe Zeichen */

/// JavaScript zählt in UTF-16 und schneidet Text manchmal mitten in einem Emoji. In JSON steht die Hälfte dann als `\ud83d`, und das ist für Rust kein Text.
/// Ersetzt solche Hälften an Ort und Stelle durch `\ufffd`.
pub(crate) fn mend(line: &mut [u8]) {
    if !line.windows(3).any(|w| w[0] == b'\\' && w[1] == b'u' && w[2] | 0x20 == b'd') { return; }
    let mut i = 0;
    while i + 1 < line.len() {
        if line[i] != b'\\' { i += 1; continue; }
        if line[i + 1] != b'u' { i += 2; continue; }
        match unit(&line[i..]) {
            Some(0xd800..0xdc00) if matches!(unit(line.get(i + 6..).unwrap_or_default()), Some(0xdc00..0xe000)) => i += 12,
            Some(0xd800..0xe000) => { line[i + 2..i + 6].copy_from_slice(b"fffd"); i += 6; }
            _ => i += 2,
        }
    }
}
/// `\uXXXX` am Anfang
fn unit(s: &[u8]) -> Option<u16> {
    let h = s.strip_prefix(b"\\u")?.get(..4)?;
    h.iter().try_fold(0u16, |n, c| Some(n << 4 | (*c as char).to_digit(16)? as u16))
}
/// Text eines Terminals: Hälften, die in zwei Zeilen reisen, finden hier wieder zusammen
#[derive(Default)]
pub(crate) struct Joiner { half: Option<u16> }
impl Joiner {
    /// raw = Text in JSON samt Anführungszeichen. Liefert die ganzen Zeichen und wie viele UTF-16-Einheiten sie samt einer jetzt ergänzten Hälfte ausmachen; eine offene zählt erst mit der zweiten.
    pub fn text(&mut self, raw: &str) -> (String, u64) {
        let s = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or_default();
        let (mut out, mut units, mut rest) = (String::with_capacity(s.len()), 0u64, s);
        while !rest.is_empty() {
            let plain = rest.find('\\').unwrap_or(rest.len());
            if plain > 0 { self.lost(&mut out, &mut units); out.push_str(&rest[..plain]); units += rest[..plain].encode_utf16().count() as u64; rest = &rest[plain..]; continue; }
            if let Some(u) = unit(rest.as_bytes()) {
                rest = &rest[6..];
                match (self.half.take(), u) {
                    (Some(h), 0xdc00..0xe000) => { out.extend(char::decode_utf16([h, u]).filter_map(Result::ok)); units += 2; continue; }
                    (Some(_), _) => { out.push('\u{fffd}'); units += 1; }
                    _ => {}
                }
                if (0xd800..0xdc00).contains(&u) { self.half = Some(u); } else { out.push(char::from_u32(u.into()).unwrap_or('\u{fffd}')); units += 1; }
                continue;
            }
            self.lost(&mut out, &mut units);
            let mut c = rest[1..].chars();
            let Some(x) = c.next() else { break };
            out.push(match x { 'n' => '\n', 'r' => '\r', 't' => '\t', 'b' => '\x08', 'f' => '\x0c', x => x });
            units += 1;
            rest = c.as_str();
        }
        (out, units)
    }
    /// Zur offenen Hälfte kommt keine zweite mehr
    fn lost(&mut self, out: &mut String, units: &mut u64) { if self.half.take().is_some() { out.push('\u{fffd}'); *units += 1; } }
    pub fn open(&self) -> u64 { u64::from(self.half.is_some()) }
    pub fn clear(&mut self) { self.half = None; }
}
