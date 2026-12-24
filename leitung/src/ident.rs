//! Ausweis eines Geräts: Kennung, Zertifikat und Unterschriften. Gegenstück zu `werkbank/src/remote/identity.ts`.
//! Der private Schlüssel ist hier nie zu sehen: Unterschreiben lässt der Kern die App, die ihn im Sicherheitsspeicher hält.
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{digest, hmac, rand::SecureRandom, signature};
use subtle::ConstantTimeEq;

/// Der Sicherheitsspeicher gibt den Schlüssel nicht her, etwa weil das Gerät noch gesperrt ist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyError;
impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Schlüssel nicht verfügbar") }
}
impl std::error::Error for KeyError {}

/// Der P-256-Schlüssel dieses Geräts. Beide Aufrufe dürfen blockieren; der Kern ruft sie nie auf einem Thread, der auch Netzverkehr bedient.
pub trait Signer: Send + Sync {
    /// SPKI in DER, 91 Byte. Legt den Schlüssel beim ersten Mal an.
    fn public_key(&self) -> Result<Vec<u8>, KeyError>;
    /// ECDSA über SHA-256 der Daten, Ergebnis in DER
    fn sign(&self, data: &[u8]) -> Result<Vec<u8>, KeyError>;
}

/* ---------------------------------------------------------------- Bausteine */

/// Setzt Felder mit vorangestellter Länge aneinander: So kann nie ein Feld ins nächste rutschen und zwei verschiedene Inhalte dieselbe Prüfsumme ergeben.
pub(crate) fn pack(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.len() + 4).sum());
    for p in parts {
        out.extend_from_slice(&(p.len() as u32).to_be_bytes());
        out.extend_from_slice(p);
    }
    out
}
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(digest::digest(&digest::SHA256, data).as_ref());
    out
}
pub(crate) fn hmac256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data).as_ref());
    out
}
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool { a.ct_eq(b).into() }
pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    // Ohne Zufall vom System gibt es keine sichere Verbindung; weiterzumachen wäre schlimmer als abzubrechen
    ring::rand::SystemRandom::new().fill(&mut b).expect("Zufall des Systems");
    b
}
pub(crate) fn b64(b: &[u8]) -> String { URL_SAFE_NO_PAD.encode(b) }

/* ---------------------------------------------------------------- Kennung */

const ABC: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Prüfsumme (SHA-256) des öffentlichen Schlüssels. Geschrieben Base32 klein ohne Auffüllung, 52 Zeichen.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceId([u8; 32]);

impl DeviceId {
    pub fn from_bytes(b: [u8; 32]) -> Self { Self(b) }
    pub fn bytes(&self) -> &[u8; 32] { &self.0 }
    pub fn of_spki(spki: &[u8]) -> Option<Self> { is_spki(spki).then(|| Self(sha256(spki))) }
    /// Nur die eine übliche Schreibweise gilt, sonst hätte ein Gerät mehrere Namen: 52 Zeichen tragen 260 Bit, die letzten vier sind immer null.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.as_bytes();
        if s.len() != 52 || !matches!(s[51], b'a' | b'q') { return None; }
        let (mut out, mut acc, mut bits, mut n) = ([0u8; 32], 0u32, 0, 0);
        for c in s {
            let v = match c { b'a'..=b'z' => c - b'a', b'2'..=b'7' => c - b'2' + 26, _ => return None };
            acc = (acc << 5 | u32::from(v)) & 0xfff;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                out[n] = (acc >> bits) as u8;
                n += 1;
            }
        }
        Some(Self(out))
    }
    /// Zeitkonstant
    pub fn same(&self, other: &Self) -> bool { same(&self.0, &other.0) }
    /// Kurzname: Er steht vorne an jeder Kennung, die von dieser Gegenstelle kommt.
    pub fn key(&self) -> String { self.to_string()[..10].to_owned() }
}
impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (mut out, mut acc, mut bits) = (String::with_capacity(52), 0u32, 0);
        for x in self.0 {
            acc = (acc << 8 | u32::from(x)) & 0xfff;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(ABC[(acc >> bits & 31) as usize] as char);
            }
        }
        out.push(ABC[(acc << (5 - bits) & 31) as usize] as char);
        f.write_str(&out)
    }
}
/// Kennungen gehören nicht ins Protokoll
impl std::fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}…", &self.to_string()[..4]) }
}

/// Kopf eines öffentlichen P-256-Schlüssels, unkomprimiert
const SPKI: [u8; 27] = [0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04];
pub(crate) fn is_spki(b: &[u8]) -> bool { b.len() == 91 && b.starts_with(&SPKI) }

/// Öffentlicher Schlüssel aus einem Zertifikat. Nur P-256 in der einen üblichen Schreibweise.
pub(crate) fn spki_of(cert: &rustls::pki_types::CertificateDer<'_>) -> Option<Vec<u8>> {
    let c = webpki::EndEntityCert::try_from(cert).ok()?;
    let spki = c.subject_public_key_info();
    is_spki(spki.as_ref()).then(|| spki.as_ref().to_vec())
}

/* ---------------------------------------------------------------- Zertifikat */

/// Ein Stück ASN.1: Kennzahl, Länge, Inhalt
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let n: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = match n {
        0..128 => vec![tag, n as u8],
        128..256 => vec![tag, 0x81, n as u8],
        _ => vec![tag, 0x82, (n >> 8) as u8, n as u8],
    };
    for p in parts { out.extend_from_slice(p); }
    out
}
const SEQ: u8 = 0x30;
const OID: u8 = 6;

/// Was dieses Gerät ausweist. Das Zertifikat ist kein Geheimnis und wird aufgehoben, damit nicht jeder Start eine Unterschrift kostet.
#[derive(Clone)]
pub struct Identity {
    pub id: DeviceId,
    pub(crate) spki: Vec<u8>,
    pub(crate) cert: Vec<u8>,
    pub(crate) signer: Arc<dyn Signer>,
}

impl Identity {
    /// Nimmt den Schlüssel der App. `cert` ist das früher ausgestellte Zertifikat; passt es nicht zum Schlüssel, entsteht ein neues. Blockiert.
    pub fn load(signer: Arc<dyn Signer>, cert: Option<Vec<u8>>) -> Result<Self, KeyError> {
        let spki = signer.public_key()?;
        let id = DeviceId::of_spki(&spki).ok_or(KeyError)?;
        let kept = cert.filter(|c| spki_of(&c.as_slice().into()).is_some_and(|s| s == spki));
        let cert = match kept { Some(c) => c, None => issue(&*signer, &spki, id)? };
        Ok(Self { id, spki, cert, signer })
    }
    pub fn cert(&self) -> &[u8] { &self.cert }

    /// Unterschreibt für genau einen Zweck, 64 Byte r‖s. Derselbe Schlüssel weist auch in TLS aus; der Anfang trennt die Zwecke:
    /// TLS unterschreibt immer etwas, das mit 64 Leerzeichen beginnt, ein Zertifikat beginnt mit 0x30, das hier mit der Länge von „werkbank-signatur-1“. Blockiert.
    pub(crate) fn sign_for(&self, purpose: &str, data: &[&[u8]]) -> Result<[u8; 64], KeyError> { raw_signature(&self.signer.sign(&signed(purpose, data))?).ok_or(KeyError) }
}
/// Was für einen Zweck unterschrieben wird
pub(crate) fn signed(purpose: &str, data: &[&[u8]]) -> Vec<u8> {
    let parts: Vec<&[u8]> = [b"werkbank-signatur-1".as_slice(), purpose.as_bytes()].into_iter().chain(data.iter().copied()).collect();
    pack(&parts)
}

/// Baut das Zertifikat genau wie `createIdentity` in TypeScript.
fn issue(signer: &dyn Signer, spki: &[u8], id: DeviceId) -> Result<Vec<u8>, KeyError> {
    let oid = |b: &[u8]| der(OID, &[b]);
    let algorithm = der(SEQ, &[&oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02])]);
    let name = der(SEQ, &[&der(0x31, &[&der(SEQ, &[&oid(&[0x55, 0x04, 0x03]), &der(0x0c, &[id.to_string().as_bytes()])])])]);
    let mut serial = random::<16>();
    serial[0] = serial[0] & 0x3f | 0x40; // positiv und ohne führende Null
    let critical = |what: &[u8], value: &[u8]| der(SEQ, &[&oid(what), &der(1, &[&[0xff]]), &der(4, &[value])]);
    let tbs = der(SEQ, &[
        &der(0xa0, &[&der(2, &[&[2]])]), &der(2, &[&serial]), &algorithm, &name,
        // Kein echtes Ablaufdatum: Es zählt allein der Schlüssel, und eine falsch gehende Uhr darf niemanden aussperren
        &der(SEQ, &[&der(0x17, &[b"200101000000Z"]), &der(0x18, &[b"99991231235959Z"])]), &name, spki,
        // keine CA, nur unterschreiben
        &der(0xa3, &[&der(SEQ, &[&critical(&[0x55, 0x1d, 0x13], &der(SEQ, &[])), &critical(&[0x55, 0x1d, 0x0f], &der(3, &[&[7, 0x80]]))])]),
    ]);
    let sig = signer.sign(&tbs)?;
    // Ein Sicherheitsspeicher, der etwas anderes unterschreibt als verlangt, fällt hier auf und nicht erst als rätselhafter Fehler in TLS
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, &spki[26..]).verify(&tbs, &sig).map_err(|_| KeyError)?;
    Ok(der(SEQ, &[&tbs, &algorithm, &der(3, &[&[0], &sig])]))
}

/// DER-Unterschrift → r‖s mit je 32 Byte, wie der Proxy sie erwartet
pub(crate) fn raw_signature(sig: &[u8]) -> Option<[u8; 64]> {
    let body = sig.strip_prefix(&[SEQ])?;
    let (&n, body) = body.split_first()?;
    if n >= 128 || body.len() != usize::from(n) { return None; }
    let mut out = [0; 64];
    let mut rest = body;
    for half in 0..2 {
        let (&n, r) = rest.strip_prefix(&[2])?.split_first()?;
        let (num, r) = r.split_at_checked(usize::from(n))?;
        let num = &num[num.iter().position(|&b| b != 0).unwrap_or(num.len())..];
        if num.len() > 32 { return None; }
        out[half * 32 + 32 - num.len()..half * 32 + 32].copy_from_slice(num);
        rest = r;
    }
    rest.is_empty().then_some(out)
}

/* ---------------------------------------------------------------- Zugangscode eines Proxys */

/// Der öffentliche, voreingestellte Proxy, den die IT-Trail GmbH betreibt, und sein Zugangscode. Er bleibt bis auf Weiteres online, kann aber jederzeit offline gehen;
/// eine Garantie für den Betrieb gibt es nicht. Wer unabhängig sein will, betreibt einen eigenen (Repo werkbank-proxy).
/// Der Code gehört nur zu diesem Proxy und ist kein Geheimnis: Er steckt in jeder Fassung und ist der Schalter, mit dem sich alte Fassungen aussperren lassen
#[derive(Clone)]
pub struct Standard { /** wie [`Proxy::origin`](crate::proto::Proxy::origin) */ pub proxy: String, pub code: String }
impl Default for Standard { fn default() -> Self { Self { proxy: "https://werkbank-proxy.ittrail.cloud".into(), code: "eDB0Z94iNTJ9ZlBjmPuSX6Xt".into() } } }
impl Standard {
    pub(crate) fn at(&self, proxy: &str) -> bool { self.proxy == proxy }
    /// Was gespeichert ist, im Link steht oder eingetippt wurde. Der öffentliche zählt an seinem Proxy wie keiner: Gespeichert klebte er nach einem Wechsel fest
    pub(crate) fn own(&self, proxy: &str, code: &str) -> Option<String> { (!code.is_empty() && !(self.at(proxy) && code == self.code)).then(|| code.to_owned()) }
    /// Der öffentliche gilt nur ohne eigenen und nur an genau diesem Proxy; ein anderer bekommt von selbst keinen Beweis damit
    pub(crate) fn access(&self, proxy: &str, own: Option<String>) -> Access { match own { Some(c) => Access::Own(c), None if self.at(proxy) => Access::Public(self.code.clone()), None => Access::None } }
}
/// Womit sich das Gerät an einem Proxy ausweist
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Access { None, Own(String), Public(String) }

/// 8 bis 64 sichtbare ASCII-Zeichen ohne Komma
pub fn is_access_code(s: &str) -> bool { (8..=64).contains(&s.len()) && s.bytes().all(|b| (b'!'..=b'~').contains(&b) && b != b',') }
/// Zeigt dem Proxy, dass die App den Code kennt, ohne ihn zu nennen
pub(crate) fn access_proof(code: &str, host: &str, nonce: &str, id: &str) -> [u8; 32] {
    hmac256(code.as_bytes(), &pack(&[b"werkbank-zugang-1", host.as_bytes(), nonce.as_bytes(), id.as_bytes()]))
}

/* ---------------------------------------------------------------- Schlüssel ohne Sicherheitsspeicher */

/// Schlüssel im Arbeitsspeicher, für Tests und die Gegenprobe. Auf Geräten liegt er im Sicherheitsspeicher.
#[cfg(any(test, feature = "soft-key"))]
pub struct SoftKey { pair: signature::EcdsaKeyPair, delay: std::time::Duration }
#[cfg(any(test, feature = "soft-key"))]
impl SoftKey {
    /// `delay` ahmt einen langsamen Sicherheitsspeicher nach
    pub fn new(delay: std::time::Duration) -> Self {
        let rng = ring::rand::SystemRandom::new();
        let doc = signature::EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, &rng).expect("Schlüssel");
        Self::from_pkcs8(doc.as_ref(), delay)
    }
    pub fn from_pkcs8(doc: &[u8], delay: std::time::Duration) -> Self {
        Self { pair: signature::EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_ASN1_SIGNING, doc, &ring::rand::SystemRandom::new()).expect("Schlüssel"), delay }
    }
}
#[cfg(any(test, feature = "soft-key"))]
impl Signer for SoftKey {
    fn public_key(&self) -> Result<Vec<u8>, KeyError> {
        use signature::KeyPair;
        Ok([&SPKI[..26], self.pair.public_key().as_ref()].concat())
    }
    fn sign(&self, data: &[u8]) -> Result<Vec<u8>, KeyError> {
        std::thread::sleep(self.delay);
        Ok(self.pair.sign(&ring::rand::SystemRandom::new(), data).map_err(|_| KeyError)?.as_ref().to_vec())
    }
}
