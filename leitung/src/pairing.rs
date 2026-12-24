//! Einladungslink und Kopplung, nur die Seite, die beitritt. Gegenstück zu `pairing.ts`; dort steht auch, warum beide Menschen bestätigen.
use std::time::Duration;

use tokio::{io::{AsyncReadExt, AsyncWrite, AsyncRead, AsyncWriteExt}, sync::oneshot, time::{Instant, timeout, timeout_at}};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory as Cat, GeneralCategoryGroup, UnicodeGeneralCategory};

use crate::{ident::{DeviceId, hmac256, is_access_code, pack, random, same, sha256}, proto::{Proxy, is_space}};

/// Link: Broken, TooNew, Own. Einladung: Expired, Spent. Kopplung: BadProof (falscher Link oder jemand mischt mit), CodeMismatch (ein Mensch sagt nein),
/// Cancelled (hier), Declined (drüben), Time, Gone, Protocol (unverständliche Nachricht)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairError { Broken, TooNew, Own, Expired, Spent, BadProof, CodeMismatch, Cancelled, Declined, Time, Gone, Protocol }

/* ---------------------------------------------------------------- Link */

/// Was im Link steht
#[derive(Clone)]
pub(crate) struct Invitation {
    pub proxy: Proxy,
    /// 16 Byte als Hex, kein Geheimnis
    pub invite: String,
    pub secret: [u8; 32],
    /// der Einladende
    pub peer: DeviceId,
    /// Zugangscode des Proxys oder ''
    pub code: String,
}
const VERSION: u8 = 1;
const SIZE: usize = 1 + 16 + 32 + 32;
const CHARS: usize = SIZE / 3 * 4;

fn is_word(c: char) -> bool { c.is_ascii_alphanumeric() || c == '_' || c == '-' }
fn six(c: char) -> u32 {
    match c { 'A'..='Z' => c as u32 - 65, 'a'..='z' => c as u32 - 71, '0'..='9' => c as u32 + 4, '-' => 62, _ => 63 }
}
/// Base64url aus geprüften Zeichen; überzählige Bits am Ende fallen weg wie in Node
fn decode(s: &[char]) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for &c in s {
        acc = (acc << 6 | six(c)) & 0xffff;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); }
    }
    out
}
/// Bis zu max Zeichen Base64url, Leerraum dazwischen ist erlaubt. Dazu, was danach kommt.
fn letters(s: &[char], max: usize) -> (Vec<char>, &[char]) {
    let (mut out, mut end, mut i) = (Vec::new(), 0, 0);
    while out.len() < max && i < s.len() {
        if is_word(s[i]) { out.push(s[i]); end = i + 1; } else if !is_space(s[i]) { break; }
        i += 1;
    }
    (out, &s[end..])
}
/// Adresse des Proxys, wenn davor `https://<proxy>/koppeln` oder `werkbank://koppeln/<proxy>` steht
fn head(before: &[char]) -> Option<Proxy> {
    let s: String = before[before.len().saturating_sub(500)..].iter().filter(|c| !is_space(**c)).collect();
    let cut = |s: &'_ str, end: &str| -> Option<usize> { s.len().checked_sub(end.len()).filter(|&i| s.as_bytes()[i..].eq_ignore_ascii_case(end.as_bytes())) };
    let s = s.strip_suffix('/').unwrap_or(&s);
    let host = |s: &str| s.bytes().rev().take_while(|b| b.is_ascii_alphanumeric() || b".:[]-".contains(b)).count();
    if let Some(i) = cut(s, "/koppeln") {
        let n = host(&s[..i]);
        let from = &s[..i - n];
        if n > 0 && let Some(start) = cut(from, "https://").or_else(|| cut(from, "http://")) { return Proxy::parse(&s[start..i]); }
    }
    let n = host(s);
    (n > 0 && cut(&s[..s.len() - n], "werkbank://koppeln/").is_some()).then(|| Proxy::parse(&s[s.len() - n..])).flatten()
}
/// Der Zugangscode hängt mit „~“ hinten am Link: Länge (1 Byte), Anfang der Prüfsumme (4), Code
fn read_code(rest: &[char]) -> Result<String, PairError> {
    let space = rest.iter().take_while(|c| is_space(**c)).count();
    let Some(after) = rest.get(space).filter(|c| **c == '~').map(|_| &rest[space + 1..]) else { return Ok(String::new()) };
    let (text, _) = letters(after, 400);
    if text.len() < 2 { return Ok(String::new()); }
    let size = 5 + (six(text[0]) << 2 | six(text[1]) >> 4) as usize;
    let b = decode(&text[..text.len().min((size * 4).div_ceil(3))]);
    if b.len() == size && let Ok(code) = std::str::from_utf8(&b[5..]) && is_access_code(code) && sha256(code.as_bytes())[..4] == b[1..5] { return Ok(code.to_owned()); }
    if space == 0 && is_word(after[0]) { return Err(PairError::Broken); }
    Ok(String::new()) // ein „~“ mit Abstand gehört zum Text drumherum
}

/// Liest den Link aus eingefügtem Text, auch mit Anrede davor, Satzzeichen dahinter und Umbrüchen mittendrin, wie Chat und Mail sie machen.
/// Ob er abgelaufen ist, steht nicht darin; das weiß erst der Proxy oder der Einladende.
pub(crate) fn read_link(text: &str, me: Option<&DeviceId>) -> Result<Invitation, PairError> {
    let mut units = 0;
    let s: String = text.chars().take_while(|c| { units += c.len_utf16(); units <= 20_000 }).filter(|c| c.general_category() != Cat::Format).collect();
    let s: Vec<char> = s.replace("%23", "#").chars().collect();
    for i in (0..s.len()).filter(|&i| s[i] == '#') {
        let Some(proxy) = head(&s[..i]) else { continue };
        let (data, rest) = letters(&s[i + 1..], CHARS);
        let v = if data.len() < 2 { 0 } else { six(data[0]) << 2 | six(data[1]) >> 4 };
        if v > u32::from(VERSION) && v < 32 { return Err(PairError::TooNew); } // vor der Länge, die sich ändern darf; größere Zahlen sind eher Müll als Zukunft
        // Klebt noch ein Buchstabe dran, ist der Link verändert; _ und - können Auszeichnung aus dem Chat sein
        if data.len() < CHARS || rest.first().is_some_and(char::is_ascii_alphanumeric) { continue; }
        let b = decode(&data);
        let Ok(b) = <[u8; SIZE]>::try_from(b) else { continue };
        if b[0] != VERSION { continue; }
        let (mut secret, mut peer) = ([0; 32], [0; 32]);
        secret.copy_from_slice(&b[17..49]);
        peer.copy_from_slice(&b[49..]);
        let peer = DeviceId::from_bytes(peer);
        if me.is_some_and(|me| peer.same(me)) { return Err(PairError::Own); }
        return Ok(Invitation { proxy, invite: b[1..17].iter().map(|x| format!("{x:02x}")).collect(), secret, peer, code: read_code(rest)? });
    }
    Err(PairError::Broken)
}

/* ---------------------------------------------------------------- Namen */

const NAME_CHARS: usize = 40;
/// Name eines Geräts, wie er angezeigt werden darf: eine Zeile, nichts Unsichtbares, nichts, was die Schreibrichtung dreht oder Zeichen auftürmt.
pub(crate) fn clean_name(s: &str) -> String {
    let (mut units, mut out, mut marks) = (0, String::new(), 0);
    for c in s.chars().take_while(|c| { units += c.len_utf16(); units <= 1000 }).nfc() {
        if matches!(c.general_category(), Cat::Format | Cat::PrivateUse) || matches!(c, '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}') { continue; }
        if is_space(c) || c.general_category() == Cat::Control { if !out.ends_with(' ') { out.push(' '); } marks = 0; continue; }
        marks = if c.general_category_group() == GeneralCategoryGroup::Mark { marks + 1 } else { 0 };
        if marks <= 3 { out.push(c); }
    }
    out.trim_matches(' ').chars().take(NAME_CHARS).collect::<String>().trim_matches(' ').to_owned()
}

/* ---------------------------------------------------------------- Bausteine der Kopplung */

const LABEL: &[u8] = b"werkbank-kopplung-1";
/// Rolle und beide Kennungen stecken darin: Ein Beweis lässt sich weder zurückwerfen noch unter anderem Schlüssel weiterreichen. a lädt ein, b tritt bei.
pub(crate) fn proof(secret: &[u8; 32], role: &str, a: &DeviceId, b: &DeviceId) -> [u8; 32] { hmac256(secret, &pack(&[LABEL, role.as_bytes(), a.bytes(), b.bytes()])) }
/// Damit legen wir uns auf unseren Zufall fest, bevor wir den von A kennen
pub(crate) fn commit(a: &DeviceId, b: &DeviceId, rand_b: &[u8; 32]) -> [u8; 32] { sha256(&pack(&[LABEL, b"zufall", a.bytes(), b.bytes(), rand_b])) }
pub(crate) fn digits(a: &DeviceId, b: &DeviceId, rand_a: &[u8], rand_b: &[u8; 32]) -> String {
    let sum = sha256(&pack(&[LABEL, b"code", a.bytes(), b.bytes(), rand_a, rand_b]));
    format!("{:06}", sum.iter().fold(0u32, |n, b| (n * 256 + u32::from(*b)) % 1_000_000))
}

const JOIN: u8 = 1;
const INVITE: u8 = 2;
const REVEAL: u8 = 3;
const YES: u8 = 4;
const STORE: u8 = 5;
const DONE: u8 = 6;
const NO: u8 = 7;
/// Gründe einer Absage auf der Leitung, als Stelle in dieser Liste
const REASONS: [PairError; 8] = [PairError::Declined, PairError::Expired, PairError::Spent, PairError::BadProof, PairError::CodeMismatch, PairError::Time, PairError::Protocol, PairError::Own];
const MAX_BODY: usize = 64 + 4 * NAME_CHARS;
const LINGER: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq)]
pub(crate) struct Paired {
    pub name: String,
    /// Die Leitung riss nach unserem Ja und vor dem Ja von drüben: Ob A gespeichert hat, zeigt erst die nächste normale Verbindung
    pub pending: bool,
}
/// Zeit für eine Nachricht
const STEP: Duration = Duration::from_secs(20);
/// Zeit für beide Menschen zusammen
const HUMAN: Duration = Duration::from_secs(300);

/// Nachrichten über den Tunnel: Art (1 Byte), Länge (2 Byte), Inhalt
struct Wire<S> { s: S, buf: Vec<u8>, until: Instant, cancel: CancellationToken }
/// told: Die andere Seite weiß es schon oder ist weg
struct Failed { why: PairError, told: bool }
impl From<PairError> for Failed { fn from(why: PairError) -> Self { Self { why, told: false } } }

impl<S: AsyncRead + AsyncWrite + Unpin> Wire<S> {
    /// Die nächste Nachricht, egal welche. Darf abgebrochen werden, ohne dass etwas verloren geht.
    async fn any(&mut self) -> Result<(u8, Vec<u8>), Failed> {
        loop {
            if let [kind, hi, lo, ..] = self.buf[..] {
                let n = usize::from(u16::from_be_bytes([hi, lo]));
                if n > MAX_BODY { return Err(PairError::Protocol.into()); }
                if self.buf.len() >= 3 + n {
                    let body = self.buf[3..3 + n].to_vec();
                    self.buf.drain(..3 + n);
                    if kind == NO { return Err(Failed { why: body.first().and_then(|i| REASONS.get(usize::from(*i))).copied().unwrap_or(PairError::Declined), told: true }); }
                    return Ok((kind, body));
                }
            }
            let mut b = [0; 512];
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => return Err(PairError::Cancelled.into()),
                r = timeout_at(self.until, self.s.read(&mut b)) => match r {
                    Err(_) => return Err(PairError::Time.into()),
                    Ok(Ok(n)) if n > 0 => self.buf.extend_from_slice(&b[..n]),
                    Ok(_) => return Err(Failed { why: PairError::Gone, told: true }),
                }
            }
        }
    }
    async fn next(&mut self, kind: u8, min: usize, max: usize) -> Result<Vec<u8>, Failed> {
        let (k, body) = self.any().await?;
        if k != kind || body.len() < min || body.len() > max { return Err(PairError::Protocol.into()); }
        Ok(body)
    }
    async fn send(&mut self, kind: u8, parts: &[&[u8]]) -> Result<(), Failed> {
        let body = parts.concat();
        let frame = [&[kind, (body.len() >> 8) as u8, body.len() as u8], &body[..]].concat();
        let out = async { self.s.write_all(&frame).await?; self.s.flush().await };
        // Was die andere Seite vor dem Abriss noch gesagt hat, liest der Nächste; darum ist ein Schreibfehler hier noch keiner
        match timeout_at(self.until, out).await { Ok(_) => Ok(()), Err(_) => Err(PairError::Time.into()) }
    }
    async fn close(mut self, code: Option<PairError>) {
        let end = async {
            if let Some(c) = code { let _ = self.send(NO, &[&[REASONS.iter().position(|r| *r == c).unwrap_or(0) as u8]]).await; }
            let _ = self.s.shutdown().await;
        };
        let _ = timeout(LINGER, end).await;
    }
}

/// Tritt bei, nachdem TLS bewiesen hat, dass am anderen Ende der Einladende sitzt. `show` bekommt Ziffern und Namen, sobald beide sie zeigen sollen; `answer` ist die Antwort
/// des Menschen (fällt sein Sender weg, gilt das als Nein). Schließt die Leitung in jedem Fall.
pub(crate) async fn run_joiner<S>(s: S, me: DeviceId, my_name: &str, i: &Invitation, cancel: CancellationToken, show: impl FnOnce(String, String), answer: oneshot::Receiver<bool>) -> Result<Paired, PairError>
where S: AsyncRead + AsyncWrite + Unpin + Send + 'static {
    let mut w = Wire { s, buf: Vec::new(), until: Instant::now() + STEP, cancel };
    match steps(&mut w, me, my_name, i, show, answer).await {
        Ok(p) => { w.close(None).await; Ok(p) }
        Err(e) => { tokio::spawn(w.close((!e.told).then_some(e.why))); Err(e.why) }
    }
}
async fn steps<S: AsyncRead + AsyncWrite + Unpin>(w: &mut Wire<S>, me: DeviceId, my_name: &str, i: &Invitation, show: impl FnOnce(String, String), mut answer: oneshot::Receiver<bool>) -> Result<Paired, Failed> {
    let (a, b, rand_b) = (i.peer, me, random::<32>());
    w.send(JOIN, &[&proof(&i.secret, "beitritt", &a, &b), &commit(&a, &b, &rand_b), clean_name(my_name).as_bytes()]).await?;
    let hello = w.next(INVITE, 64, MAX_BODY).await?;
    if !same(&hello[..32], &proof(&i.secret, "einladung", &a, &b)) { return Err(PairError::BadProof.into()); }
    let mut name = clean_name(std::str::from_utf8(&hello[64..]).map_err(|_| PairError::Protocol)?);
    if name.is_empty() { name = a.key(); }
    w.until = Instant::now() + STEP;
    w.send(REVEAL, &[&rand_b]).await?;

    w.until = Instant::now() + HUMAN;
    show(digits(&a, &b, &hello[32..64], &rand_b), name.clone());
    // SPEICHERN vor dem eigenen Ja schickt nur jemand, der etwas vorspielt; etwas anderes als eine Absage kann hier nicht kommen
    let yes = tokio::select! { biased; m = w.any() => { m?; return Err(PairError::Protocol.into()); } r = &mut answer => r.unwrap_or(false) };
    if !yes { return Err(PairError::CodeMismatch.into()); }
    w.send(YES, &[]).await?;
    match w.next(STORE, 0, 0).await {
        Ok(_) => {}
        // Vielleicht ging genau sein SPEICHERN verloren: Dann führt A uns schon, und niemand sonst könnte das je klären
        Err(Failed { why: PairError::Gone, .. }) => return Ok(Paired { name, pending: true }),
        Err(e) => return Err(e),
    }
    w.until = Instant::now() + STEP;
    w.send(DONE, &[]).await?;
    Ok(Paired { name, pending: false })
}
