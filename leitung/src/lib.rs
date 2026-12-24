//! Die Seite eines reinen Clients gegenüber einer Werkbank: Ausweis, Proxy, Leitung, TLS, Kopplung, HTTP/2, Stand.
//!
//! Maßgeblich ist der TypeScript-Code in `werkbank/src/remote`; jedes Modul nennt sein Gegenstück. Der Proxy gilt als Gegner, was von einer Gegenstelle kommt,
//! als fremder Inhalt. Einstieg ist [`Hub`]: Er hält alle Kopplungen und Leitungen und mischt den Stand aller Gegenstellen.
//!
//! **Kennungen** in allem, was der Hub liefert und annimmt, tragen vorne die Gegenstelle: `@<kurz>~<Kennung drüben>`, siehe [`peer_of`], [`bare`], [`with_peer`].
//!
//! **Threads:** Rückrufe kommen von eigenen Threads und dürfen den Hub aufrufen: [`Events`] alle von einem, [`TermSink`] je Terminal von einem. Ein [`TermSink`], der blockiert, bremst die
//! Ausgabe drüben und hält sonst niemanden auf.
#![forbid(unsafe_code)]

mod client;
mod hub;
mod ident;
mod msg;
mod net;
mod pairing;
mod parting;
mod proto;
mod relay;
mod routes;
mod state;
mod store;
mod tls;
mod wire;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod sim;
#[cfg(test)]
mod feind;
#[cfg(test)]
mod zug;
#[cfg(test)]
mod angriff;
#[cfg(test)]
mod auftrag;
#[cfg(test)]
mod luecke;

pub use hub::{Attachment, DeviceInfo, Events, FarFile, FileKind, Granted, Hub, LinkInfo, MessageKind, Options, Os, Pairing, PairStep, PeerInfo, PeerStatus, Receipt, Submitted, TermSink, Times, Tunnel, Unsent};
pub use ident::{DeviceId, KeyError, Signer, Standard, is_access_code};
#[cfg(any(test, feature = "soft-key"))]
pub use ident::SoftKey;
pub use msg::{Fail, Msg, Param, Result};
pub use state::*;

/// Kurzname der Gegenstelle oder '' bei einer Kennung ohne
pub fn peer_of(id: &str) -> &str { split_id(id).0 }
/// Kennung, wie sie auf dem PC der Gegenstelle heißt
pub fn bare(id: &str) -> &str { split_id(id).1 }
pub fn with_peer(key: &str, id: &str) -> String { if id.is_empty() { String::new() } else { format!("@{key}~{id}") } }
fn split_id(id: &str) -> (&str, &str) {
    match id.strip_prefix('@').and_then(|r| r.split_at_checked(10)) {
        Some((key, rest)) if rest.starts_with('~') && key.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7')) => (key, &rest[1..]),
        _ => ("", id),
    }
}

/// Unter Android einmal je Prozess, bevor ein Hub startet: Die Prüfung der Proxy-Zertifikate läuft dort über Java. Dazu gehört die Klasse
/// `org.rustls.platformverifier.CertificateVerifier` aus dem Paket `rustls-platform-verifier-android` ins AAR.
#[cfg(target_os = "android")]
pub use rustls_platform_verifier::android::init_with_env as init_android;
