//! Bausteine für Meldungen und Fehler, und der Weg von denen der Leitung zu denen der App
use crate::types::{Fail, Phrase};
use leitung::{Msg, Param};

pub fn say(key: &str) -> Phrase {
    Phrase { key: key.into(), params: Default::default() }
}
pub fn say_with(key: &str, params: &[(&str, &str)]) -> Phrase {
    Phrase { key: key.into(), params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
}
pub fn fail(key: &str) -> Fail {
    Fail::Failed { phrase: say(key) }
}
impl From<Phrase> for Fail {
    fn from(phrase: Phrase) -> Self {
        Fail::Failed { phrase }
    }
}
/// Höchstens so viele Zeichen, gezählt wie in JavaScript und nie mitten in einem
pub fn cut(s: &str, most: usize) -> String {
    let mut units = 0;
    s.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= most
        })
        .collect()
}
/// Eine Werkbank kann neuer sein als die App und Bausteine schicken, zu denen es hier noch keinen Text gibt
fn known(key: &str) -> bool {
    use std::{collections::HashSet, sync::OnceLock};
    static KEYS: OnceLock<HashSet<&str>> = OnceLock::new();
    KEYS.get_or_init(|| include_str!("keys.txt").lines().collect()).contains(key)
}
impl From<Msg> for Phrase {
    fn from(m: Msg) -> Self {
        match m {
            Msg::Text(text) => say_with("app.plain", &[("text", &text)]),
            Msg::Key { k, .. } if !known(&k) => say("remote.errFailed"),
            Msg::Key { k, p } => Phrase {
                key: k,
                params: p.into_iter().map(|(k, v)| (k, match v { Param::Text(s) => s, Param::Number(n) => n.to_string() })).collect(),
            },
        }
    }
}
impl From<leitung::Fail> for Fail {
    fn from(f: leitung::Fail) -> Self {
        Fail::Failed { phrase: f.msg.into() }
    }
}
