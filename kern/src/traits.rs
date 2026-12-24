//! Was die App dem Kern mitgibt. Jeder Rückruf kommt von einem Hintergrund-Thread und nie unter einer Sperre des Kerns: Die App darf darin jede
//! Funktion des Kerns aufrufen, soll aber nicht lange bleiben.
use crate::{
    types::{KeyError, MessageKind, Part, Phrase},
    unsent::Unsent,
};
use std::sync::Arc;

/// Der Ausweis im Sicherheitsspeicher. Der private Schlüssel verlässt ihn nie
#[uniffi::export(foreign)]
pub trait Identity: Send + Sync {
    /// Öffentlicher Schlüssel, P-256, SPKI in DER; legt ihn beim ersten Mal an
    fn public_key(&self) -> Result<Vec<u8>, KeyError>;
    /// ECDSA über SHA-256 der Daten, Unterschrift in DER
    fn sign(&self, data: Vec<u8>) -> Result<Vec<u8>, KeyError>;
}

/// Schlüssel für das, was der Kern auf dem Gerät ablegt
#[uniffi::export(foreign)]
pub trait Vault: Send + Sync {
    /// 32 zufällige Byte aus dem Sicherheitsspeicher, beim ersten Mal angelegt
    fn cache_key(&self) -> Result<Vec<u8>, KeyError>;
}

#[uniffi::export(foreign)]
pub trait Watcher: Send + Sync {
    /// Gebündelt, höchstens ein paar Mal je Sekunde
    fn changed(&self, parts: Vec<Part>);
    /// Etwas für die Meldungszeile
    fn message(&self, kind: MessageKind, phrase: Phrase);
    /// Getipptes ging nicht hinaus oder ist unterwegs verloren gegangen. Eine `message` dazu kommt nicht: Zeig den Grund am Terminal oder in der Meldungszeile und
    /// biete an, es noch einmal zu schicken. Schreib den Text nirgends von selbst hin, er kann ein Passwort sein
    fn unsent(&self, lost: Arc<Unsent>);
}

/// Wohin ein Terminal schreibt. Je Terminal kommen die Aufrufe der Reihe nach
#[uniffi::export(foreign)]
pub trait TermSink: Send + Sync {
    /// Neuer Anfang: Bildschirm und Rollspeicher leeren, gleich kommt der ganze Inhalt. Jedes Anhängen, auch das von selbst nach einem Abriss, beginnt mit `reset` oder `resumed`
    fn reset(&self);
    /// Es geht weiter, wo dieser Bildschirm steht: Gleich kommt, was inzwischen verpasst wurde, vielleicht nichts
    fn resumed(&self);
    /// Alles Nachgereichte ist da, ab hier geschieht es gerade. Kommt einmal nach jedem `reset` und `resumed`, außer es kommt vorher das nächste oder `ended`.
    /// Bis dahin keine Antworten des Terminal-Bausteins an `write` geben und nicht läuten: Die Fragen im Verlauf sind längst beantwortet
    fn caught_up(&self);
    /// UTF-8, kann mitten in einer Steuerfolge enden, nie mitten in einem Zeichen
    fn data(&self, bytes: Vec<u8>);
    /// So groß ist das Terminal am PC jetzt. mine = Es richtet sich nach diesem Gerät; sonst bestimmt gerade `by`, und das Bild wird verkleinert
    fn size(&self, cols: u16, rows: u16, mine: bool, by: String);
    /// Das Programm darin ist zu Ende, endgültig
    fn ended(&self, code: i32);
    /// Am PC gerade nicht zu haben: nicht mehr freigegeben, oder der PC hat neu gestartet. Welches von beiden, sagt er mit Absicht nicht. Es ist kein Ende:
    /// Den Bildschirm stehen lassen, `remote.errRefused` dazu zeigen und angehängt bleiben. Kommt es wieder, folgt von selbst `reset` oder `resumed`
    fn away(&self);
}

#[uniffi::export(foreign)]
pub trait UploadProgress: Send + Sync {
    /// false bricht das Hochladen ab
    fn progress(&self, sent: u64, total: u64) -> bool;
}
