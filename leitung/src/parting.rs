//! Beweis einer Trennung, Gegenstück zu `parting.ts`. Der Proxy richtet Trennungen aus, auch wenn die andere Seite gerade weg ist. Glaubte man ihm aufs Wort, könnte er allein
//! jede Kopplung aufheben. Darum unterschreibt, wer trennt; der Proxy hebt den Beweis auf und reicht ihn weiter, ohne ihn zu lesen.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

use crate::ident::{DeviceId, Identity, b64, signed};

/// Zweck der Unterschrift; unterschrieben wird [von, an, Kopplung, Zeitpunkt]
const PURPOSE: &str = "werkbank-getrennt-1";

/// Eine Trennung, von der die andere Seite noch nichts weiß
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Parting {
    pub id: String,
    pub proxy: String,
    /// Nummer der Einladung, aus der die Kopplung entstand; '' = unbekannt
    pub pairing: String,
    pub at: i64,
}
impl Parting {
    /// „Zeitpunkt.Kopplung.Schlüssel.Unterschrift“. Der Schlüssel ist dabei, weil sich eine Gegenstelle vielleicht nur die Kennung merkt, und die ist seine Prüfsumme. Blockiert.
    pub fn prove(&self, me: &Identity) -> Option<String> {
        let (from, at) = (me.id.to_string(), self.at.to_string());
        let sig = me.sign_for(PURPOSE, &[from.as_bytes(), self.id.as_bytes(), self.pairing.as_bytes(), at.as_bytes()]).ok()?;
        Some(format!("{at}.{}.{}.{}", self.pairing, b64(&me.spki), b64(&sig)))
    }
}

/// Hat `from` diese Kopplung mit `me` aufgehoben? Eine Trennung gilt nur für die Kopplung, die sie nennt: Sonst höbe eine alte, die der Proxy aufgehoben hat, auch die nächste auf.
/// Nennt eine der beiden Seiten keine Nummer, weil sie mit einer älteren Version gekoppelt hat, muss der Zeitpunkt nach dem Beginn der Kopplung liegen. Geht dabei eine Uhr falsch,
/// gilt im Zweifel nichts.
pub(crate) fn proves(proof: &str, from: DeviceId, me: DeviceId, pairing: &str, since: i64) -> bool {
    let parts: Vec<&str> = proof.split('.').collect();
    let &[at, theirs, spki, sig] = &*parts else { return false };
    let (Ok(spki), Ok(sig)) = (URL_SAFE_NO_PAD.decode(spki), URL_SAFE_NO_PAD.decode(sig)) else { return false };
    if DeviceId::of_spki(&spki) != Some(from) || !(1..=16).contains(&at.len()) || !at.bytes().all(|b| b.is_ascii_digit()) { return false; }
    let fits = if theirs.is_empty() || pairing.is_empty() { at.parse::<i64>().is_ok_and(|t| t > since) } else { theirs == pairing };
    let data = signed(PURPOSE, &[from.to_string().as_bytes(), me.to_string().as_bytes(), theirs.as_bytes(), at.as_bytes()]);
    fits && UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &spki[26..]).verify(&data, &sig).is_ok()
}
