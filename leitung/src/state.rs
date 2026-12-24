//! Der Stand einer Gegenstelle: Typen, Säubern und Anwenden der Unterschiede, Mischen mehrerer Gegenstellen. Gegenstück zu `sync.ts`.
//! Stände sind unveränderlich: Dasselbe `Arc` heißt gleicher Inhalt.
use std::{borrow::Cow, collections::{BTreeMap, HashMap, HashSet}, sync::Arc};

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, value::RawValue};
use unicode_normalization::UnicodeNormalization;

use crate::{proto::is_space, routes::{self, Field, Kind, LINK_URL, PATH, Shape, TIME, WEB, WEB_OR_NONE, f, id, int, num, o, text}, wire, with_peer};

/// Zeiten in Millisekunden seit 1970. Drüben können sie Bruchteile haben, hier braucht sie niemand.
fn whole<'d, D: Deserializer<'d>>(d: D) -> std::result::Result<i64, D::Error> { Ok(f64::deserialize(d)? as i64) }

/// Lesen = ansehen; Arbeiten = Agents und Terminals bedienen, also alles, was das Konto drüben kann
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Level { #[default] #[serde(rename = "lesen")] View, #[serde(rename = "arbeiten")] Work }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Shared { #[default] #[serde(rename = "keine")] None, #[serde(rename = "auswahl")] Some, #[serde(rename = "alle")] All }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveStatus { Idle, Busy, Waiting, Shell, Starting }
/// Here = läuft in der Werkbank drüben, External = etwa im Windows Terminal
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place { #[serde(rename = "hier")] Here, #[serde(rename = "extern")] External }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason { Done, Waiting }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum By { #[serde(rename = "claude")] Claude, #[serde(rename = "du")] You }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind { Other, Image, Pdf, Markdown, Html, Text, Table, Office, Video, Audio, Model }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TermKind { Shell, Claude }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String, pub name: String, pub root: String, pub dirs: Vec<String>,
    /// 0 bis 11, eine der zwölf Emaille-Farben
    pub hue: u8,
    pub mark: String, pub pinned: bool, pub hidden: bool,
    #[serde(deserialize_with = "whole")] pub last_activity: i64,
    #[serde(default)] pub level: Level,
    /// Ganze Kennung der Gegenstelle
    #[serde(default)] pub peer: String,
    /// Die Gegenstelle ist gerade nicht erreichbar: Liste und Namen stehen noch, öffnen lässt sich nichts
    #[serde(default)] pub offline: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String, pub project_id: String, pub cwd: String, pub title: String, pub icon: String, pub last_prompt: String,
    #[serde(deserialize_with = "whole")] pub last_activity: i64,
    #[serde(deserialize_with = "whole")] pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub pty_id: Option<String>,
    pub keep: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub live: Option<Live>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub attention: Option<Attention>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub status: LiveStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub waiting_for: Option<String>,
    #[serde(rename = "where")] pub place: Place,
    #[serde(deserialize_with = "whole")] pub started_at: i64,
    #[serde(deserialize_with = "whole")] pub status_at: i64,
    #[serde(default, rename = "memMB", skip_serializing_if = "Option::is_none")] pub mem_mb: Option<f64>,
}
/// Braucht den Menschen
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attention { pub reason: Reason, #[serde(deserialize_with = "whole")] pub at: i64 }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: String, pub project_id: String, pub name: String,
    /// Leer bei Bildern, die nur im Chatverlauf stecken
    pub path: String,
    pub kind: AssetKind, pub by: By,
    #[serde(deserialize_with = "whole")] pub at: i64,
    #[serde(deserialize_with = "whole")] pub size: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub session_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub id: String, pub project_id: String, pub url: String, pub title: String, pub pinned: bool, pub manual: bool, pub by: By,
    #[serde(deserialize_with = "whole")] pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub session_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: String, pub project_id: String, pub name: String, pub url: String, pub domains: Vec<String>, pub is_protected: bool, pub has_password: bool, pub edit_url: String,
    #[serde(deserialize_with = "whole")] pub at: i64,
    pub manual: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact { pub id: String, pub project_id: String, pub name: String, pub role: String, pub company: String, pub email: String, pub phone: String, pub note: String }
/// Laufende Web-App; `url` zeigt immer auf den PC der Gegenstelle selbst
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub id: String, pub project_id: String, pub port: u16, pub url: String, pub title: String, pub process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub session_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Script { pub project_id: String, pub dir: String, pub name: String, pub command: String }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    pub id: String, pub project_id: String, pub name: String, pub dir: String,
    #[serde(deserialize_with = "whole")] pub at: i64,
    #[serde(rename = "durationS")] pub duration_s: f64,
    pub audio: Vec<Audio>, pub videos: Vec<Video>, pub shots: Vec<Shot>, pub attention: Vec<Span>,
    /// Pfad innerhalb der Aufnahme oder ''
    pub transcript: String,
    pub linked: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Audio { pub kind: String, pub file: String, #[serde(rename = "offsetS")] pub offset_s: f64 }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Video { pub id: String, pub file: String, #[serde(rename = "startS")] pub start_s: f64, #[serde(rename = "stopS")] pub stop_s: f64, pub width: f64, pub height: f64 }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shot { pub id: String, pub file: String, pub annotated: String, pub t: f64, pub description: String }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Span { pub start: f64, pub end: f64 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermInfo { pub id: String, pub kind: TermKind, pub session_id: String, pub project_id: String, pub name: String, pub icon: String, pub exited: bool }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermExit { pub pty_id: String, pub session_id: String, #[serde(deserialize_with = "whole")] pub code: i64, pub early: bool }

pub type List<T> = Arc<Vec<Arc<T>>>;
/// Alles, was zu sehen ist. Jede Liste ist fertig sortiert: Projekte, Sitzungen nach letzter Tätigkeit, Assets, Links, Seiten, Aufnahmen das Neueste zuerst.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub projects: List<Project>, pub sessions: List<Session>, pub assets: List<Asset>, pub links: List<Link>, #[serde(rename = "sitebin")] pub sites: List<Site>,
    pub contacts: List<Contact>, pub apps: List<App>, pub scripts: List<Script>, pub meetings: List<Meeting>,
}

/* ---------------------------------------------------------------- Formen der Einträge */

/// Was je Eintrag hereinkommt: Hier nicht Genanntes gibt es nicht
pub(crate) trait Entry: Sized + PartialEq + Serialize + DeserializeOwned {
    const SHAPE: Shape;
    /// Mehr nehmen wir nicht; was vorne steht, ist das Neueste
    const LIMIT: usize;
    fn key(&self) -> Cow<'_, str>;
    fn project(&self) -> &str;
    /// Letzter Schliff nach dem Säubern
    fn mend(&mut self) {}
    /// Dasselbe mit dem Kurznamen der Gegenstelle vor jeder Kennung
    fn tagged(&self, w: &Whose) -> Self;
    fn sort(_all: &mut [Arc<Self>]) {}
}
/// Wem ein Eintrag gehört und wie es um die Gegenstelle steht
#[derive(Clone, PartialEq)]
pub(crate) struct Whose { pub key: String, pub id: String, pub off: bool, pub level: Option<Level> }
impl Whose {
    fn tag(&self, x: &str) -> String { with_peer(&self.key, x) }
    fn tag_opt(&self, x: &Option<String>) -> Option<String> { x.as_ref().map(|x| self.tag(x)) }
    fn view(&self) -> bool { self.level == Some(Level::View) }
}
const PROJECT: Field = f("projectId", id(Kind::Project));
const SESSION: Field = o("sessionId", id(Kind::Session));
const WHO: Field = f("by", Shape::One(&["claude", "du"]));
const AT: Field = f("at", TIME);
const SECS: Shape = num(-1e9, 1e9);
fn is_domain(s: &str) -> bool { !s.is_empty() && !s.chars().any(|c| is_space(c) || "/\\@?#<>\"'".contains(c)) }

impl Entry for Project {
    const LIMIT: usize = 3000;
    const SHAPE: Shape = Shape::Obj(&[
        f("id", id(Kind::Project)), f("name", text(200)), f("root", PATH), f("dirs", Shape::List(&PATH, 100)), f("hue", int(0.0, 11.0)), f("mark", text(6)), f("pinned", Shape::Flag), f("hidden", Shape::Flag),
        f("lastActivity", TIME), o("level", Shape::One(&["lesen", "arbeiten"])),
    ]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.id }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), peer: w.id.clone(), offline: w.off, level: w.level.unwrap_or_default(), ..self.clone() } }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| -x.last_activity); }
}
impl Entry for Session {
    const LIMIT: usize = 6000;
    const SHAPE: Shape = Shape::Obj(&[
        f("id", id(Kind::Session)), PROJECT, f("cwd", PATH), f("title", text(1000)), f("icon", text(8)), f("lastPrompt", text(400)), f("lastActivity", TIME), f("createdAt", TIME), o("ptyId", id(Kind::Pty)), f("keep", Shape::Flag),
        o("live", Shape::Obj(&[
            f("status", Shape::One(&["idle", "busy", "waiting", "shell", "starting"])), o("waitingFor", text(300)), f("where", Shape::One(&["extern", "hier"])), f("startedAt", TIME), f("statusAt", TIME), o("memMB", num(0.0, 1e7)),
        ])),
        o("attention", Shape::Obj(&[f("reason", Shape::One(&["done", "waiting"])), AT])),
    ]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self {
        let mut s = Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), pty_id: w.tag_opt(&self.pty_id), ..self.clone() };
        if w.off { (s.live, s.pty_id, s.attention) = (None, None, None); }
        if w.view() { s.attention = None; } // wo ich nur zusehe, braucht mich niemand
        s
    }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| -x.last_activity); }
}
impl Entry for Asset {
    const LIMIT: usize = 20_000;
    const SHAPE: Shape = Shape::Obj(&[
        f("id", id(Kind::Asset)), PROJECT, f("name", Shape::File), f("path", PATH), f("kind", Shape::One(&["other", "image", "pdf", "markdown", "html", "text", "table", "office", "video", "audio", "model"])),
        WHO, AT, f("size", num(0.0, 1e15)), SESSION,
    ]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), session_id: w.tag_opt(&self.session_id), ..self.clone() } }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| -x.at); }
}
impl Entry for Link {
    const LIMIT: usize = 20_000;
    const SHAPE: Shape = Shape::Obj(&[f("id", id(Kind::Link)), PROJECT, f("url", LINK_URL), f("title", text(1000)), f("pinned", Shape::Flag), f("manual", Shape::Flag), WHO, AT, SESSION]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), session_id: w.tag_opt(&self.session_id), ..self.clone() } }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| -x.at); }
}
impl Entry for Site {
    const LIMIT: usize = 3000;
    const SHAPE: Shape = Shape::Obj(&[
        f("id", id(Kind::Site)), PROJECT, f("name", text(300)), f("url", WEB), f("domains", Shape::List(&routes::only(253, is_domain), 50)), f("isProtected", Shape::Flag), f("hasPassword", Shape::Flag), f("editUrl", WEB_OR_NONE), AT, f("manual", Shape::Flag),
    ]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), ..self.clone() } }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| -x.at); }
}
impl Entry for Contact {
    const LIMIT: usize = 3000;
    const SHAPE: Shape = Shape::Obj(&[f("id", id(Kind::Contact)), PROJECT, f("name", text(300)), f("role", text(300)), f("company", text(300)), f("email", text(320)), f("phone", text(100)), f("note", text(20_000))]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), ..self.clone() } }
    /// Wie im deutschen Wörterbuch: Umlaute und Akzente stehen bei ihrem Grundbuchstaben
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_cached_key(|x| (x.name.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect::<String>().to_lowercase().replace('ß', "ss"), x.name.clone())); }
}
impl Entry for App {
    const LIMIT: usize = 500;
    const SHAPE: Shape = Shape::Obj(&[f("id", id(Kind::App)), PROJECT, f("port", int(1.0, 65535.0)), f("url", WEB), f("title", text(200)), f("process", text(100)), SESSION]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    /// Eine laufende App ist immer eine auf jenem PC; alles andere wäre eine untergeschobene Adresse.
    fn mend(&mut self) {
        let here = url::Url::parse(&self.url).is_ok_and(|u| matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) && u.port_or_known_default() == Some(self.port));
        if !here { self.url = format!("http://localhost:{}/", self.port); }
    }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), session_id: w.tag_opt(&self.session_id), ..self.clone() } }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| x.port); }
}
impl Entry for Script {
    const LIMIT: usize = 1000;
    const SHAPE: Shape = Shape::Obj(&[PROJECT, f("dir", PATH), f("name", text(100)), f("command", text(1000))]);
    fn key(&self) -> Cow<'_, str> { format!("{}|{}", self.project_id, self.dir).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self { Self { project_id: w.tag(&self.project_id), ..self.clone() } }
}
impl Entry for Meeting {
    const LIMIT: usize = 3000;
    const SHAPE: Shape = Shape::Obj(&[
        f("id", id(Kind::Meeting)), PROJECT, f("name", Shape::File), f("dir", PATH), AT, f("durationS", num(0.0, 1e7)),
        f("audio", Shape::List(&Shape::Obj(&[f("kind", text(20)), f("file", Shape::Rel { empty: false }), f("offsetS", SECS)]), 20)),
        f("videos", Shape::List(&Shape::Obj(&[f("id", text(100)), f("file", Shape::Rel { empty: false }), f("startS", SECS), f("stopS", SECS), f("width", num(0.0, 1e5)), f("height", num(0.0, 1e5))]), 500)),
        f("shots", Shape::List(&Shape::Obj(&[f("id", text(100)), f("file", Shape::Rel { empty: false }), f("annotated", Shape::Rel { empty: true }), f("t", SECS), f("description", text(10_000))]), 5000)),
        f("attention", Shape::List(&Shape::Obj(&[f("start", SECS), f("end", SECS)]), 2000)), f("transcript", Shape::Rel { empty: true }), f("linked", Shape::Flag),
    ]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self { Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), ..self.clone() } }
    fn sort(all: &mut [Arc<Self>]) { all.sort_by_key(|x| -x.at); }
}
/// Alle Sammlungen: Feld in [`State`] und Name auf der Leitung
macro_rules! colls { ($do:ident) => { $do!(projects "projects", sessions "sessions", assets "assets", links "links", sites "sitebin", contacts "contacts", apps "apps", scripts "scripts", meetings "meetings") } }

/* ---------------------------------------------------------------- Unterschiede */

type Raw<'a> = BTreeMap<Cow<'a, str>, &'a RawValue>;
/// So schwer darf ein einzelner Eintrag sein, siehe [`wire::weight`]. Der größte erlaubte, ein Meeting mit 5000 Bildern, wiegt 7 Millionen
pub(crate) const MAX_ENTRY: usize = 20_000_000;
/// Wendet einen Unterschied von drüben an und säubert dabei jeden Eintrag. Scheitert nie: Unbrauchbares fällt weg, Unverändertes bleibt dasselbe `Arc`.
pub(crate) fn apply(old: &State, indexing: &mut f64, raw: &str) -> State {
    let mut s = old.clone();
    let Ok(d) = serde_json::from_str::<Raw>(raw) else { return s };
    macro_rules! each { ($($field:ident $name:literal),*) => { $(if let Some(p) = d.get($name) { patch(&mut s.$field, p.get()); })* } }
    colls!(each);
    if let Some(n) = d.get("indexing").and_then(|n| n.get().parse::<f64>().ok()) { *indexing = n.clamp(0.0, 1.0); }
    s
}
fn patch<T: Entry>(list: &mut List<T>, raw: &str) {
    const KEY: Shape = routes::only(5000, |s| !s.chars().any(|c| c < ' '));
    let Ok(p) = serde_json::from_str::<Raw>(raw) else { return };
    let items = |name: &str| p.get(name).and_then(|l| serde_json::from_str::<Vec<&RawValue>>(l.get()).ok()).unwrap_or_default().into_iter().take(T::LIMIT).filter_map(|x| wire::read(x.get().as_bytes(), MAX_ENTRY));
    // Was davon im alten Stand schon steht, wird herausgenommen; der Platz bleibt, sonst rückte jedes Mal alles Übrige auf
    let mut set: IndexMap<String, Option<T>> = IndexMap::new();
    for v in items("set") {
        let Some(mut x) = routes::soft(&T::SHAPE, v).and_then(|v| serde_json::from_value::<T>(v).ok()) else { continue };
        x.mend();
        set.insert(x.key().into_owned(), Some(x));
    }
    let string = |v| if let Some(Value::String(s)) = routes::soft(&KEY, v) { Some(s) } else { None };
    let del: HashSet<String> = items("del").filter_map(string).collect();
    let order: Vec<(String, String)> = items("order").filter_map(|v| { let Value::Array(l) = v else { return None }; let mut l = l.into_iter().take(2).filter_map(string); Some((l.next()?, l.next()?)) }).collect();

    let old = list.clone();
    let mut all: IndexMap<Cow<str>, Arc<T>> = IndexMap::with_capacity(old.len() + set.len());
    for x in old.iter() {
        let k = x.key();
        if del.contains(&*k) { continue; }
        let now = match set.get_mut(&*k).and_then(Option::take) { Some(n) if n != **x => Arc::new(n), _ => x.clone() };
        all.insert(k, now);
    }
    for (k, x) in set { if let Some(x) = x { all.insert(k.into(), Arc::new(x)); } }
    let mut out: Vec<Arc<T>> = if order.is_empty() { all.into_values().collect() } else { reorder(&all, &order) };
    out.truncate(T::LIMIT);
    if out.len() != old.len() || out.iter().zip(old.iter()).any(|(a, b)| !Arc::ptr_eq(a, b)) { *list = Arc::new(out); }
}
/// Nimmt für alles, was inhaltlich gleich geblieben ist, das bisherige `Arc`: Nach dem Wiederverbinden kommt der ganze Stand neu, zu sehen ist aber nur, was sich geändert hat.
pub(crate) fn reuse(old: &State, mut new: State) -> State {
    fn list<T: Entry>(old: &List<T>, new: &mut List<T>) {
        let had: HashMap<Cow<str>, &Arc<T>> = old.iter().map(|x| (x.key(), x)).collect();
        let out: Vec<Arc<T>> = new.iter().map(|x| had.get(&x.key()).filter(|o| ***o == *x).map_or_else(|| x.clone(), |o| (*o).clone())).collect();
        *new = if out.len() == old.len() && out.iter().zip(old.iter()).all(|(a, b)| Arc::ptr_eq(a, b)) { old.clone() } else { Arc::new(out) };
    }
    macro_rules! each { ($($field:ident $name:literal),*) => { $(list(&old.$field, &mut new.$field);)* } }
    colls!(each);
    new
}
/// order nennt nur, wer umzieht: [Eintrag, sein neuer Vorgänger], '' = ganz nach vorne
fn reorder<'a, T>(all: &'a IndexMap<Cow<'a, str>, Arc<T>>, order: &'a [(String, String)]) -> Vec<Arc<T>> {
    struct Chain<'a, T> { all: &'a IndexMap<Cow<'a, str>, Arc<T>>, next: HashMap<&'a str, &'a str>, out: IndexMap<&'a str, &'a Arc<T>> }
    impl<'a, T> Chain<'a, T> {
        /// Hängt an, was hinter from gehört. remove: Ein Kreis von drüben endet so
        fn follow(&mut self, mut from: &'a str) {
            while let Some(k) = self.next.remove(from) { if let Some(x) = self.all.get(k) { self.out.insert(k, x); } from = k; }
        }
    }
    let mut c = Chain { all, next: order.iter().map(|(k, before)| (&**before, &**k)).collect(), out: IndexMap::with_capacity(all.len()) };
    let moved: HashSet<&str> = order.iter().map(|(k, _)| &**k).collect();
    c.follow("");
    for (k, x) in all { if !moved.contains(&**k) { c.out.insert(k, x); c.follow(k); } }
    for (k, x) in all { c.out.entry(k).or_insert(x); } // Vorgänger unbekannt: nur bei einer Gegenstelle, die Unsinn schickt
    c.out.into_values().cloned().collect()
}
/// Wie viel Platz der Stand auf der Leitung bräuchte
pub(crate) fn size_of(s: &State) -> usize {
    struct Count(usize);
    impl std::io::Write for Count { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.0 += b.len(); Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
    let mut n = Count(0);
    let _ = serde_json::to_writer(&mut n, s);
    n.0
}

/* ---------------------------------------------------------------- Mischen */

/// Ansichtssache je Projekt, unter der Kennung samt Kurznamen. Sie bleibt auf diesem Gerät.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Look { #[serde(default, skip_serializing_if = "Option::is_none")] pub hue: Option<u8>, #[serde(default)] pub pinned: bool, #[serde(default)] pub hidden: bool }
pub(crate) struct Part { pub whose: Whose, pub state: Arc<State> }

struct Memo<T> { from: List<T>, whose: Option<Whose>, ids: Arc<HashSet<String>>, made: HashMap<usize, (Arc<T>, Arc<T>)>, out: Vec<Arc<T>> }
impl<T> Default for Memo<T> { fn default() -> Self { Self { from: Default::default(), whose: None, ids: Default::default(), made: HashMap::new(), out: Vec::new() } } }
#[derive(Default)]
struct Memos { projects: Memo<Project>, sessions: Memo<Session>, assets: Memo<Asset>, links: Memo<Link>, sites: Memo<Site>, contacts: Memo<Contact>, apps: Memo<App>, scripts: Memo<Script>, meetings: Memo<Meeting> }

/// Mischt die Stände aller Gegenstellen zu einem. Was sich nicht geändert hat, behält sein `Arc`, und die Oberfläche zeichnet es nicht neu.
#[derive(Default)]
pub(crate) struct Mixer { memos: HashMap<String, Memos>, last: Arc<State> }
impl Mixer {
    pub fn mix(&mut self, parts: &[Part], looks: &HashMap<String, Look>) -> Arc<State> {
        self.memos.retain(|k, _| parts.iter().any(|p| p.whose.key == *k));
        for p in parts {
            let m = self.memos.entry(p.whose.key.clone()).or_default();
            let ids = if Arc::ptr_eq(&m.projects.from, &p.state.projects) { m.projects.ids.clone() } else {
                let ids: HashSet<String> = p.state.projects.iter().map(|x| x.id.clone()).collect();
                if ids == *m.projects.ids { m.projects.ids.clone() } else { Arc::new(ids) }
            };
            macro_rules! each { ($($field:ident $name:literal),*) => { $(tag_all(&mut m.$field, &p.state.$field, &p.whose, &ids, $name, looks);)* } }
            colls!(each);
        }
        let mut out = State::default();
        let mut same = true;
        macro_rules! each { ($($field:ident $name:literal),*) => { $(
            let mut all: Vec<_> = parts.iter().filter_map(|p| self.memos.get(&p.whose.key)).flat_map(|m| m.$field.out.iter().cloned()).collect();
            Entry::sort(&mut all);
            let was = &self.last.$field;
            out.$field = if all.len() == was.len() && all.iter().zip(was.iter()).all(|(a, b)| Arc::ptr_eq(a, b)) { was.clone() } else { same = false; Arc::new(all) };
        )* } }
        colls!(each);
        if !same { self.last = Arc::new(out); }
        self.last.clone()
    }
}
fn tag_all<T: Entry + Styled>(m: &mut Memo<T>, from: &List<T>, whose: &Whose, ids: &Arc<HashSet<String>>, name: &str, looks: &HashMap<String, Look>) {
    let (same_from, same_whose) = (Arc::ptr_eq(&m.from, from), m.whose.as_ref() == Some(whose));
    if same_from && same_whose && Arc::ptr_eq(&m.ids, ids) && !T::STYLED { return; }
    let mut old = std::mem::take(&mut m.made);
    m.out.clear();
    if !(whose.off && matches!(name, "apps" | "scripts")) { // was lief, ist von hier aus nicht mehr zu sehen
        for x in from.iter().filter(|x| ids.contains(x.project())) {
            let at = Arc::as_ptr(x) as usize;
            let was = old.remove(&at).map(|(_, y)| y);
            let y = match was {
                Some(y) if same_whose && !T::STYLED => y,
                was => { let mut y = x.tagged(whose); y.style(looks); was.filter(|w| **w == y).unwrap_or_else(|| Arc::new(y)) }
            };
            m.out.push(y.clone());
            m.made.insert(at, (x.clone(), y));
        }
    }
    (m.from, m.whose, m.ids) = (from.clone(), Some(whose.clone()), ids.clone());
}
/// Nur Projekte haben etwas, das der Mensch hier selbst einstellt
trait Styled { const STYLED: bool = false; fn style(&mut self, _looks: &HashMap<String, Look>) {} }
impl Styled for Project {
    const STYLED: bool = true;
    /// Farbe wie auf dem PC, wo das Projekt liegt: Sie ist sein Erkennungszeichen. Angeheftet und ausgeblendet wird je Gerät.
    fn style(&mut self, looks: &HashMap<String, Look>) {
        let l = looks.get(&self.id).copied().unwrap_or_default();
        self.hue = l.hue.unwrap_or(self.hue).min(11);
        (self.pinned, self.hidden) = (l.pinned, l.hidden);
    }
}
macro_rules! plain { ($($t:ident)*) => { $(impl Styled for $t {})* } }
plain!(Session Asset Link Site Contact App Script Meeting);
