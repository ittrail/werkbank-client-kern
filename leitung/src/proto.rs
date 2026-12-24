//! Sprache mit dem Proxy, Gegenstück zu `protocol.ts`. Was hier nicht genau passt, gibt es nicht.
use std::time::Duration;

use serde_json::{Map, Value, json};
use url::Url;

use crate::ident::DeviceId;

pub(crate) const RELAY_PROTOCOL: u64 = 1;
pub(crate) const CONTROL: &str = "/geraet";
pub(crate) const LINE: &str = "/leitung/";
/// Zweck der Unterschrift bei der Anmeldung; unterschrieben wird [host, nonce, id]
pub(crate) const LOGIN_PURPOSE: &str = "proxy-anmeldung";
/// Erste Nachricht auf einer Leitung: Beide Enden sind da.
pub(crate) const GO: &str = "los";
/// So lange ohne Lebenszeichen gilt eine Verbindung als tot; der Proxy meldet sich alle 25 s
pub(crate) const DEAD: Duration = Duration::from_secs(90);
pub(crate) const MAX_ALLOW: usize = 1000;
/// So viele Trennungen passen mit ihren Beweisen neben eine volle Liste in eine Nachricht
pub(crate) const MAX_PARTINGS: usize = 100;
pub(crate) const MAX_CONTROL: usize = 96 * 1024;
/// So groß schneiden wir unsere Stücke; der Proxy lässt etwas mehr durch
pub(crate) const CHUNK: usize = 64 * 1024;
pub(crate) const MAX_FRAME: usize = 128 * 1024;

/// Gründe, mit denen der Proxy eine Verbindung schließt
pub(crate) mod close {
    pub const ENDING: u16 = 4000;
    pub const REPLACED: u16 = 4001;
    pub const DENIED: u16 = 4002;
    pub const VERSION: u16 = 4003;
    pub const LIMIT: u16 = 4004;
    pub const PROTOCOL: u16 = 4005;
    pub const NOT_PICKED: u16 = 4006;
    pub const ACCESS: u16 = 4008;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelayError { Offline, /** Für den Proxy ist sie da, aber niemand hebt ab: Er hält wohl eine tote Verbindung noch für lebendig und meldet deshalb nicht, wenn sie wirklich wiederkommt */ NotPicked, NotPaired, UnknownInvite, Overloaded, Refused, ProxyGone }

#[derive(Debug, PartialEq)]
pub(crate) enum FromProxy {
    Question { v: u64, nonce: String },
    Welcome,
    /// alle, die gerade da sind; Antwort auf „erlaubt“
    There(Vec<DeviceId>),
    Presence(DeviceId, bool),
    /// Sie habe getrennt; ohne gültigen Beweis ist das nur eine Behauptung
    Removed(DeviceId, Option<String>),
    Line { n: u64, id: DeviceId, key: String },
    Ok(u64),
    Error(u64, RelayError),
}
/// Übernimmt nur Bekanntes. None heißt übergehen: Neues darf ein neuerer Proxy schicken. Rufe (`anruf`) stehen bewusst nicht darin: Ein reiner Client bietet nichts an.
/// Nicht abzuheben ist die sparsamste Absage. Eine ältere Werkbank hält uns dann für nicht da und fragt nur noch jede Minute; ein Nein im Tunnel hieße für sie dagegen „entkoppelt“.
pub(crate) fn read(text: &str) -> Option<FromProxy> {
    let m: Map<String, Value> = serde_json::from_str(text).ok()?;
    let id = || m.get("id")?.as_str().and_then(DeviceId::parse);
    let count = |k: &str| m.get(k)?.as_u64().filter(|n| *n < 1 << 53);
    let n = || count("n");
    let secret = |k: &str| m.get(k)?.as_str().filter(|s| s.len() == 43 && word(s)).map(str::to_owned);
    Some(match m.get("t")?.as_str()? {
        "frage" => FromProxy::Question { v: count("v")?, nonce: secret("nonce")? },
        "willkommen" => FromProxy::Welcome,
        "da" => {
            let ids = m.get("ids")?.as_array().filter(|l| l.len() <= MAX_ALLOW)?;
            FromProxy::There(ids.iter().map(|x| x.as_str().and_then(DeviceId::parse)).collect::<Option<_>>()?)
        }
        "anwesend" => FromProxy::Presence(id()?, m.get("da")?.as_bool()?),
        "getrennt" => FromProxy::Removed(id()?, m.get("beweis").and_then(Value::as_str).filter(|p| p.len() <= 300).map(str::to_owned)),
        "leitung" => FromProxy::Line { n: n()?, id: id()?, key: secret("key")? },
        "ok" => FromProxy::Ok(n()?),
        "fehler" => FromProxy::Error(n()?, match m.get("code")?.as_str()? {
            "offline" => RelayError::Offline,
            "nichtGekoppelt" => RelayError::NotPaired,
            "einladungUnbekannt" => RelayError::UnknownInvite,
            "ueberlastet" => RelayError::Overloaded,
            "abgelehnt" => RelayError::Refused,
            _ => return None,
        }),
        _ => return None,
    })
}
fn word(s: &str) -> bool { s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') }

/// partings = Beweise für Geräte, die jetzt nicht mehr auf der Liste stehen (`parting.rs`). Ein älterer Proxy übergeht sie.
pub(crate) fn allowed(ids: &[DeviceId], partings: Map<String, Value>) -> Value {
    let mut m = json!({ "t": "erlaubt", "ids": ids.iter().map(DeviceId::to_string).collect::<Vec<_>>() });
    if !partings.is_empty() { m["getrennt"] = partings.into(); }
    m
}
pub(crate) fn receipt(id: DeviceId) -> Value { json!({ "t": "quittung", "id": id.to_string() }) }
pub(crate) fn dial(n: u64, id: DeviceId) -> Value { json!({ "t": "waehlen", "n": n, "id": id.to_string() }) }
pub(crate) fn dial_invite(n: u64, invite: &str) -> Value { json!({ "t": "einladungWaehlen", "n": n, "invite": invite }) }

/* ---------------------------------------------------------------- Adresse */

/// Was JavaScript mit \s meint
pub(crate) fn is_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// Adresse eines Proxys, immer in derselben Schreibweise
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Proxy { origin: String, host: String, pub name: String, pub port: u16, pub plain: bool }
impl Proxy {
    /// Macht aus dem, was ein Mensch eintippt, eine Adresse: „werkbank-proxy.example.at“ → „https://werkbank-proxy.example.at“. Unverschlüsselt nur auf dem eigenen Gerät.
    pub fn parse(input: &str) -> Option<Self> {
        let s = input.trim_matches(is_space);
        if s.is_empty() || s.encode_utf16().count() > 300 || s.contains(is_space) { return None; }
        let given = s.split_once("://").is_some_and(|(p, _)| p.starts_with(|c: char| c.is_ascii_alphabetic()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b)));
        let u = Url::parse(&if given { s.to_owned() } else { format!("https://{s}") }).ok()?;
        if !matches!(u.scheme(), "http" | "https" | "ws" | "wss") || !u.username().is_empty() || u.password().is_some() { return None; }
        let name = u.host_str().filter(|h| !h.is_empty())?;
        let local = name == "localhost" || name == "[::1]" || name.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_loopback());
        // Ohne Angabe läuft auf dem eigenen Gerät kaum je TLS
        let plain = local && (!given || matches!(u.scheme(), "http" | "ws"));
        let host = u.port().map_or_else(|| name.to_owned(), |p| format!("{name}:{p}"));
        let full = Url::parse(&format!("{}://{host}", if plain { "http" } else { "https" })).ok()?;
        let name = full.host_str()?.to_owned();
        let host = full.port().map_or_else(|| name.clone(), |p| format!("{name}:{p}"));
        Some(Self { origin: full.origin().ascii_serialization(), host, port: full.port_or_known_default()?, name, plain })
    }
    /// Etwa `https://proxy.example`
    pub fn origin(&self) -> &str { &self.origin }
    /// Name samt Port, wie er im Kopf `Host` steht und unterschrieben wird
    pub fn host(&self) -> &str { &self.host }
    pub fn socket(&self, path: &str) -> String { format!("{}://{}{path}", if self.plain { "ws" } else { "wss" }, self.host) }
}
