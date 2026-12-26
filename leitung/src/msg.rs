//! Meldungen reisen als Baustein (Schlüssel und Werte); erst die App macht Text in der Sprache des Menschen daraus.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error, ser::SerializeMap};
use serde_json::{Map, Value};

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

/// Geschrieben wie auf der Leitung: ein Text oder `{ k, p }`
impl Serialize for Msg {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let (k, p) = match self { Self::Text(t) => return s.serialize_str(t), Self::Key { k, p } => (k, p) };
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("k", k)?;
        if !p.is_empty() { m.serialize_entry("p", &p.iter().map(|(k, x)| (k.clone(), match x { Param::Number(n) => Value::from(*n), Param::Text(t) => Value::from(t.as_str()) })).collect::<Map<_, _>>())?; }
        m.end()
    }
}
impl<'d> Deserialize<'d> for Msg {
    fn deserialize<D: Deserializer<'d>>(d: D) -> std::result::Result<Self, D::Error> { crate::routes::read_msg(&Value::deserialize(d)?).ok_or_else(|| D::Error::custom("keine Meldung")) }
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
