//! Meldungen reisen als Baustein (Schlüssel und Werte); erst die App macht Text in der Sprache des Menschen daraus.
#[derive(Debug, Clone, PartialEq)]
pub enum Param { Number(f64), Text(String) }
impl From<&str> for Param { fn from(s: &str) -> Self { Self::Text(s.to_owned()) } }
impl From<String> for Param { fn from(s: String) -> Self { Self::Text(s) } }

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// `bereich.schluessel` aus den Textdateien mit den Werten für die Platzhalter
    Key { k: String, p: Vec<(String, Param)> },
    /// Fremdes, das niemand übersetzt, etwa eine Meldung von Windows
    Text(String),
}
impl Msg {
    pub fn new(key: &str) -> Self { Self::Key { k: key.to_owned(), p: Vec::new() } }
    pub fn with(key: &str, name: &str, value: impl Into<Param>) -> Self { Self::Key { k: key.to_owned(), p: vec![(name.to_owned(), value.into())] } }
    /// Schlüssel oder '' bei fremdem Text
    pub fn key(&self) -> &str { match self { Self::Key { k, .. } => k, Self::Text(_) => "" } }
}

/// Etwas ging nicht, mit einem Text für den Menschen. Dieselben Schlüssel wie am Desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail { pub msg: Msg }
impl Fail {
    pub(crate) fn new(key: &str) -> Self { Self { msg: Msg::new(key) } }
}
impl From<Msg> for Fail { fn from(msg: Msg) -> Self { Self { msg } } }
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(match self.msg.key() { "" => "remote.errFailed", k => k }) }
}
impl std::error::Error for Fail {}
pub type Result<T> = std::result::Result<T, Fail>;
