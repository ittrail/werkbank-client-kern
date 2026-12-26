//! Der Stand einer Gegenstelle: Typen, Säubern und Anwenden der Unterschiede, Mischen mehrerer Gegenstellen. Gegenstück zu `sync.ts`.
//! Stände sind unveränderlich: Dasselbe `Arc` heißt gleicher Inhalt.
use std::{borrow::Cow, collections::{BTreeMap, HashMap, HashSet}, sync::Arc};

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, value::RawValue};
use unicode_normalization::UnicodeNormalization;

use crate::{msg::Msg, proto::is_space, routes::{self, CLOCK, DAYS, Field, Kind, LINK_URL, PATH, PROMPT, REPEAT, Shape, TIME, WEB, WEB_OR_NONE, f, id, int, num, o, text}, wire, with_peer};

/// Zeiten in Millisekunden seit 1970. Drüben können sie Bruchteile haben, hier braucht sie niemand.
fn whole<'d, D: Deserializer<'d>>(d: D) -> std::result::Result<i64, D::Error> { Ok(f64::deserialize(d)? as i64) }
fn whole_opt<'d, D: Deserializer<'d>>(d: D) -> std::result::Result<Option<i64>, D::Error> { Ok(Option::<f64>::deserialize(d)?.map(|x| x as i64)) }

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
    /// Am Limit stehen geblieben und seither nicht weitergelaufen
    #[serde(default, skip_serializing_if = "Option::is_none")] pub limit: Option<Halt>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Halt {
    pub kind: LimitKind,
    /// Wann es laut Claude neu beginnt; das kann schon vorbei sein
    #[serde(deserialize_with = "whole")] pub resets: i64,
    /// Seit wann sie steht
    #[serde(deserialize_with = "whole")] pub at: i64,
    /// Dann macht sie von selbst weiter, der Mensch hat es eingeschaltet
    #[serde(default, deserialize_with = "whole_opt", skip_serializing_if = "Option::is_none")] pub again: Option<i64>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat { #[serde(rename = "einmal")] Once, #[serde(rename = "taeglich")] Daily, #[serde(rename = "werktags")] Workdays, #[serde(rename = "woechentlich")] Weekly }
/// Skipped = Es stand schon ein Lauf offen; Missed = Der PC lief nicht
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome { #[serde(rename = "ausgelassen")] Skipped, #[serde(rename = "gestartet")] Started, #[serde(rename = "verpasst")] Missed, #[serde(rename = "fehlgeschlagen")] Failed }
/// Ein Auftrag, den jener PC zu einer Zeit selbst startet. Uhrzeit und Tage gelten in seiner Ortszeit
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String, pub project_id: String, pub title: String, pub prompt: String,
    /// HH:MM
    pub time: String,
    pub repeat: Repeat,
    /// Bei Weekly: 1 = Montag bis 7 = Sonntag
    pub days: Vec<u8>,
    /// Bei Once: JJJJ-MM-TT, sonst ''
    pub date: String,
    pub on: bool,
    /// Nächster Zeitpunkt, 0 = keiner
    #[serde(deserialize_with = "whole")] pub next: i64,
    /// Die letzten fünf Läufe, der neueste zuerst
    pub runs: Vec<PlanRun>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRun {
    /// Wann er dran war
    #[serde(deserialize_with = "whole")] pub at: i64,
    pub result: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub why: Option<Msg>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermInfo { pub id: String, pub kind: TermKind, pub session_id: String, pub project_id: String, pub name: String, pub icon: String, pub exited: bool }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermExit { pub pty_id: String, pub session_id: String, #[serde(deserialize_with = "whole")] pub code: i64, pub early: bool }

/// Limits des Claude-Abos: fünf Stunden und Woche
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitKind { FiveHour, SevenDay }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub kind: LimitKind,
    /// Verbraucht in Prozent
    pub used: f64,
    /// Wann es neu beginnt; danach gilt der Wert nicht mehr
    #[serde(deserialize_with = "whole")] pub resets: i64,
    /// Wann Claude ihn dort gemeldet hat
    #[serde(deserialize_with = "whole")] pub at: i64,
}
/// Ein Claude-Konto. `id` ist eine Prüfsumme; `name` ist leer, wenn der PC ihn nicht nennen will
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: String, pub name: String, pub plan: String, pub limits: Vec<Limit>,
    /// Ganze Kennungen der Gegenstellen, auf denen es benutzt wird. Reist nicht mit, das weiß nur, wer es empfängt
    #[serde(default)] pub on: Vec<String>,
}

pub type List<T> = Arc<Vec<Arc<T>>>;
/// Alles, was zu sehen ist. Jede Liste ist fertig sortiert: Projekte, Sitzungen nach letzter Tätigkeit, Assets, Links, Seiten, Aufnahmen das Neueste zuerst, Zeitpläne der nächste.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub projects: List<Project>, pub sessions: List<Session>, pub assets: List<Asset>, pub links: List<Link>, #[serde(rename = "sitebin")] pub sites: List<Site>,
    pub contacts: List<Contact>, pub apps: List<App>, pub scripts: List<Script>, pub meetings: List<Meeting>,
    /// Fehlt in Ständen, die eine ältere App gespeichert hat
    #[serde(default)] pub plans: List<Plan>,
    /// Dasselbe Konto auf mehreren PCs ist ein Eintrag. Abgelaufenes fehlt erst, wenn sich wieder etwas ändert: [`Account::current`]
    #[serde(default)] pub accounts: Arc<Vec<Account>>,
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
const LIMIT_KIND: Field = f("kind", routes::only(20, |s| matches!(s, "five_hour" | "seven_day")));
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
        o("attention", Shape::Obj(&[f("reason", Shape::One(&["done", "waiting"])), AT])), o("limit", Shape::Obj(&[LIMIT_KIND, f("resets", TIME), AT, o("again", TIME)])),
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
/// JJJJ-MM-TT oder ''
fn is_date(s: &str) -> bool { s.is_empty() || (s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 4 | 7) { b == b'-' } else { b.is_ascii_digit() })) }
impl Entry for Plan {
    const LIMIT: usize = 100;
    const SHAPE: Shape = Shape::Obj(&[
        f("id", id(Kind::Plan)), PROJECT, f("title", text(200)), f("prompt", PROMPT), CLOCK, REPEAT, f("days", DAYS), f("date", routes::only(10, is_date)), f("on", Shape::Flag), f("next", TIME),
        f("runs", Shape::List(&Shape::Obj(&[AT, f("result", Shape::One(&["ausgelassen", "gestartet", "verpasst", "fehlgeschlagen"])), SESSION, o("why", Shape::Msg)]), 5)),
    ]);
    fn key(&self) -> Cow<'_, str> { (&*self.id).into() }
    fn project(&self) -> &str { &self.project_id }
    fn tagged(&self, w: &Whose) -> Self {
        let runs = self.runs.iter().map(|r| PlanRun { session_id: w.tag_opt(&r.session_id), ..r.clone() }).collect();
        Self { id: w.tag(&self.id), project_id: w.tag(&self.project_id), runs, ..self.clone() }
    }
    /// Was als Nächstes dran ist, steht vorne; Ausgeschaltetes hinten
    fn sort(all: &mut [Arc<Self>]) { all.sort_by(|a, b| (a.next == 0, a.next, &a.title, &a.id).cmp(&(b.next == 0, b.next, &b.title, &b.id))); }
}
/// Alle Sammlungen: Feld in [`State`] und Name auf der Leitung
macro_rules! colls { ($do:ident) => { $do!(projects "projects", sessions "sessions", assets "assets", links "links", sites "sitebin", contacts "contacts", apps "apps", scripts "scripts", meetings "meetings", plans "plans") } }

/* ---------------------------------------------------------------- Konten */

const ACCOUNTS: Shape = Shape::List(&Shape::Obj(&[
    f("id", routes::only(64, |s| s.len() >= 8 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))), f("name", text(100)), f("plan", text(100)),
    f("limits", Shape::List(&Shape::Obj(&[LIMIT_KIND, f("used", num(0.0, 1000.0)), f("resets", TIME), AT]), 5)),
]), 20);
impl Account {
    /// Was davon noch gilt. Weiter als 40 Tage voraus beginnt kein Limit neu, sonst bliebe ein falscher Wert für immer stehen
    pub fn current(&self, now: i64) -> impl Iterator<Item = &Limit> { self.limits.iter().filter(move |l| l.resets > now && l.resets < now.saturating_add(40 * 86_400_000)) }
}
/// Fügt Konten verschiedener PCs zusammen, wie `join` in werkbank/src/shared/verbrauch.ts: gleiche Kennung = eine Zeile, je Limit der jüngste Wert
pub(crate) fn join_accounts<'a>(all: impl Iterator<Item = (&'a str, &'a Account)>, now: i64) -> Vec<Account> {
    let mut out: IndexMap<&str, Account> = IndexMap::new();
    // Wessen Uhr weit vorgeht, der hat nicht automatisch recht
    let age = |l: &Limit| if l.at > now + 5 * 60_000 { 0 } else { l.at };
    for (whose, a) in all {
        let was = out.entry(&a.id).or_insert_with(|| Account { limits: vec![], on: vec![], ..a.clone() });
        if was.name.is_empty() { was.name.clone_from(&a.name); }
        if was.plan.is_empty() { was.plan.clone_from(&a.plan); }
        if !was.on.iter().any(|x| x == whose) { was.on.push(whose.to_owned()); }
        for l in a.current(now) {
            match was.limits.iter_mut().find(|x| x.kind == l.kind) { Some(x) => if age(l) > age(x) { *x = l.clone(); }, None => was.limits.push(l.clone()) }
        }
        was.limits.sort_by_key(|l| l.kind == LimitKind::SevenDay);
    }
    out.into_values().filter(|a| !a.limits.is_empty()).collect()
}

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
    // Konten reisen immer alle zusammen: Es sind höchstens eine Handvoll
    if let Some(a) = d.get("accounts").filter(|a| a.get().starts_with('[')).and_then(|a| wire::read(a.get().as_bytes(), MAX_ENTRY)).and_then(|v| routes::soft(&ACCOUNTS, v)).and_then(|v| serde_json::from_value::<Vec<Account>>(v).ok())
        && a != *s.accounts { s.accounts = Arc::new(a); }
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
    if old.accounts == new.accounts { new.accounts = old.accounts.clone(); }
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
struct Memos { projects: Memo<Project>, sessions: Memo<Session>, assets: Memo<Asset>, links: Memo<Link>, sites: Memo<Site>, contacts: Memo<Contact>, apps: Memo<App>, scripts: Memo<Script>, meetings: Memo<Meeting>, plans: Memo<Plan> }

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
        let accounts = join_accounts(parts.iter().flat_map(|p| p.state.accounts.iter().map(|a| (&*p.whose.id, a))), crate::client::now_ms());
        out.accounts = if accounts == *self.last.accounts { self.last.accounts.clone() } else { same = false; Arc::new(accounts) };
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
plain!(Session Asset Link Site Contact App Script Meeting Plan);
