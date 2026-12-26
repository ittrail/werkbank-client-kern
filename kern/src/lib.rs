//! Der gemeinsame Kern der Mobil-Apps. Darunter liegt `werkbank-leitung` (Verbindung und Stand), darüber die Bindungen für Swift und Kotlin.
//! Einstieg ist [`Client`]; `Client::demo` zeigt dieselbe Schnittstelle mit erfundenen Daten.
#[cfg(target_os = "android")]
mod android;
mod answers;
mod bell;
mod cache;
mod client;
mod demo;
mod demo_term;
mod engine;
mod fuzzy;
mod local;
mod plan;
mod rt;
mod say;
mod term;
mod traits;
mod types;
mod unsent;
mod usage;
mod view;

pub use client::Client;
pub use term::Term;
pub use traits::*;
pub use types::*;
pub use unsent::Unsent;

uniffi::setup_scaffolding!();

/// Zufall als Hexziffern
pub(crate) fn random_hex(bytes: usize) -> String {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut b = vec![0u8; bytes];
    SystemRandom::new().fill(&mut b).expect("Zufall");
    b.iter().map(|x| format!("{x:02x}")).collect()
}
