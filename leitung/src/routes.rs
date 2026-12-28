//! Formen und Methoden: was hereinkommen darf, welche Kennungen wo stecken, welches Recht ein Aufruf braucht. Gegenstück zu `routes.ts`, ohne alles, was nur am Desktop Sinn hat.
use serde_json::{Map, Value};
use url::Url;

use crate::{Level, bare, msg::{Msg, Param}, peer_of, with_peer};

/// Folder = Ordner, der vorne sagt, auf welchem PC er liegt; Peer = ganze Kennung einer Gegenstelle
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind { Session, Project, Pty, Asset, Link, Site, Contact, Meeting, App, Entry, Plan, Folder, Peer }

/* ---------------------------------------------------------------- Formen */

pub(crate) enum Shape {
    /// empty: '' ist erlaubt
    Id { kind: Kind, empty: bool },
    /// raw: Steuerzeichen bleiben. Nur für Inhalt, der gezeigt und nirgends eingefügt wird
    Text { max: usize, ok: Option<fn(&str) -> bool>, raw: bool },
    Num { min: f64, max: f64, whole: bool },
    Flag,
    /// Das erste gilt, wenn eine Gegenstelle etwas Unbekanntes schickt
    One(&'static [&'static str]),
    List(&'static Shape, usize),
    /// Genau so viele, sonst passt es nicht
    Full(&'static Shape, usize),
    Obj(&'static [Field]),
    /// `{ ok: true, … }`; eine Absage ist vorher schon ein Fehler geworden
    Reply(&'static [Field]),
    /// mail: auch mailto. loose: „a.at/x“ ohne https:// ist erlaubt und wird ergänzt
    Url { mail: bool, empty: bool, loose: bool },
    /// einzelner Dateiname
    File,
    /// Pfad innerhalb eines Ordners
    Rel { empty: bool },
    /// Meldung zum Anzeigen, siehe [`read_msg`]
    Msg,
}
pub(crate) struct Field { pub name: &'static str, pub shape: Shape, pub opt: bool }

pub(crate) const fn id(kind: Kind) -> Shape { Shape::Id { kind, empty: false } }
pub(crate) const fn maybe(kind: Kind) -> Shape { Shape::Id { kind, empty: true } }
pub(crate) const fn text(max: usize) -> Shape { Shape::Text { max, ok: None, raw: false } }
pub(crate) const fn only(max: usize, ok: fn(&str) -> bool) -> Shape { Shape::Text { max, ok: Some(ok), raw: false } }
pub(crate) const fn num(min: f64, max: f64) -> Shape { Shape::Num { min, max, whole: false } }
pub(crate) const fn int(min: f64, max: f64) -> Shape { Shape::Num { min, max, whole: true } }
pub(crate) const fn f(name: &'static str, shape: Shape) -> Field { Field { name, shape, opt: false } }
pub(crate) const fn o(name: &'static str, shape: Shape) -> Field { Field { name, shape, opt: true } }
pub(crate) const PATH: Shape = text(1000);
pub(crate) const TIME: Shape = num(0.0, 8.64e15);
pub(crate) const WEB: Shape = Shape::Url { mail: false, empty: false, loose: false };
pub(crate) const WEB_OR_NONE: Shape = Shape::Url { mail: false, empty: true, loose: false };
pub(crate) const LINK_URL: Shape = Shape::Url { mail: true, empty: false, loose: false };
const TYPED: Shape = Shape::Url { mail: false, empty: false, loose: true };
const LONG: Shape = Shape::Text { max: 4_000_000, ok: None, raw: true };
/// Subagents heißen nur zusammen mit ihrer Sitzung etwas: Ihre Kennung bekommt keinen PC davor
const fn agent() -> Shape { only(64, |s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))) }
const AGENTS: Shape = Shape::List(&Shape::Obj(&[
    f("id", agent()), f("title", text(300)), f("type", text(100)), f("model", text(100)), f("at", TIME), f("until", TIME), f("state", Shape::One(&["fertig", "laeuft", "abgebrochen"])), f("steps", int(0.0, 1e6)),
]), 200);
const HISTORY: Shape = Shape::Obj(&[
    f("turns", Shape::List(&Shape::Obj(&[
        f("role", Shape::One(&["claude", "du"])), f("text", LONG), f("at", TIME), o("tools", int(0.0, 1e6)), o("images", int(0.0, 1e4)), o("agents", AGENTS), o("assets", Shape::List(&id(Asset), 12)),
    ]), 20_000)),
    f("before", int(0.0, 1_125_899_906_842_624.0)),
    o("now", Shape::Obj(&[f("at", TIME), f("tools", int(0.0, 1e6)), f("agents", AGENTS)])),
]);

/// Strenges Prüfen hat etwas Unpassendes gefunden
#[derive(Debug, PartialEq)]
pub(crate) struct Bad;
pub(crate) struct Fit<'a> {
    /// true: Unpassendes wird abgelehnt. false: Es wird gekürzt, ersetzt oder weggelassen
    pub strict: bool,
    /// Bildet jede Kennung ab; None = weglassen
    pub id: &'a mut dyn FnMut(Kind, &str) -> Option<String>,
}
impl Fit<'_> {
    fn bad(&self, soft: Option<Value>) -> Result<Option<Value>, Bad> { if self.strict { Err(Bad) } else { Ok(soft) } }

    /// Baut einen Wert nach seiner Form neu auf: Nur bekannte Felder kommen durch. None = fehlt oder passt nicht.
    pub fn fit(&mut self, s: &Shape, opt: bool, v: Option<Value>) -> Result<Option<Value>, Bad> {
        if opt && matches!(v, None | Some(Value::Null)) { return Ok(None); }
        match s {
            Shape::Id { kind, empty } => {
                let Some(Value::String(v)) = v else { return self.bad(None) };
                if longer(&v, 5000) || v.chars().any(|c| c < ' ' || c == '\x7f') || (v.is_empty() && !empty) { return self.bad(None); }
                if v.is_empty() { return Ok(Some(v.into())); }
                Ok((self.id)(*kind, &v).filter(|x| !x.is_empty()).map(Value::from).or_else(|| (*empty && !opt).then(|| "".into())))
            }
            Shape::Text { max, ok, raw } => {
                let Some(Value::String(mut v)) = v else { return self.bad((!opt && ok.is_none()).then(|| "".into())) };
                if ok.is_some_and(|ok| !ok(&v)) { return self.bad(None); }
                if longer(&v, *max) { if self.strict { return Err(Bad); } v.truncate(cut(&v, *max).len()); }
                // Namen, Pfade und Notizen landen auch in der Eingabe eines Agents. Ein ESC darin beendete dort das Einfügen, und der Rest wäre schon getippt
                if !self.strict && !raw && v.chars().any(is_control) { v.retain(|c| !is_control(c)); }
                Ok(Some(v.into()))
            }
            Shape::Num { min, max, whole } => match v {
                Some(Value::Number(n)) => {
                    let is = n.as_f64().unwrap_or(0.0);
                    let fits = (if *whole { (is + 0.5).floor() } else { is }).max(*min).min(*max);
                    if fits == is { Ok(Some(n.into())) } else { self.bad(Some(number(fits))) }
                }
                _ => self.bad((!opt).then(|| number(0f64.min(*max).max(*min)))),
            },
            Shape::Flag => match v { Some(v @ Value::Bool(_)) => Ok(Some(v)), _ => self.bad((!opt).then_some(Value::Bool(false))) },
            Shape::One(of) => match v { Some(Value::String(v)) if of.contains(&v.as_str()) => Ok(Some(v.into())), _ => self.bad((!opt).then(|| of[0].into())) },
            Shape::List(of, max) => {
                let Some(Value::Array(v)) = v else { return self.bad((!opt).then(|| Value::Array(vec![]))) };
                if v.len() > *max { self.bad(None)?; }
                let mut out = Vec::with_capacity(v.len().min(*max));
                for x in v.into_iter().take(*max) { out.extend(self.fit(of, false, Some(x))?); }
                Ok(Some(out.into()))
            }
            Shape::Full(of, n) => {
                if v.as_ref().and_then(Value::as_array).is_none_or(|v| v.len() != *n) { return self.bad(None); }
                self.fit(&Shape::List(of, *n), opt, v)
            }
            Shape::Obj(of) | Shape::Reply(of) => {
                let Some(Value::Object(mut v)) = v else { return self.bad(None) };
                let mut out = Map::new();
                if matches!(s, Shape::Reply(_)) {
                    if v.get("ok") != Some(&Value::Bool(true)) { return self.bad(None); }
                    out.insert("ok".into(), true.into());
                }
                for x in *of {
                    match self.fit(&x.shape, x.opt, v.remove(x.name))? { Some(y) => { out.insert(x.name.into(), y); } None if x.opt => {} None => return Ok(None) }
                }
                Ok(Some(out.into()))
            }
            Shape::Url { mail, empty, loose } => {
                let Some(Value::String(mut v)) = v else { return self.bad(empty.then(|| "".into())) };
                if *empty && v.is_empty() { return Ok(Some(v.into())); }
                if *loose && !v.split_once("://").is_some_and(|(p, _)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphabetic())) { v.insert_str(0, "https://"); }
                let good = !longer(&v, 4000) && !v.chars().any(|c| c < ' ') && Url::parse(&v).is_ok_and(|u| matches!(u.scheme(), "http" | "https") || (*mail && u.scheme() == "mailto"));
                if good { Ok(Some(v.into())) } else { self.bad(empty.then(|| "".into())) }
            }
            Shape::File => {
                let Some(Value::String(v)) = v else { return self.bad(None) };
                let safe = safe_name(&v);
                if safe == v { Ok(Some(v.into())) } else { self.bad(Some(safe.into())) }
            }
            Shape::Rel { empty } => match v {
                Some(Value::String(v)) if (*empty && v.is_empty()) || is_rel(&v) => Ok(Some(v.into())),
                _ => self.bad(empty.then(|| "".into())),
            },
            Shape::Msg => match v.as_ref().and_then(read_msg).and_then(|m| serde_json::to_value(m).ok()) { Some(m) => Ok(Some(m)), None => self.bad(None) },
        }
    }
}
/// Ganze Zahlen als solche, damit sie sich ohne Umweg lesen lassen
fn number(x: f64) -> Value { if x.fract() == 0.0 && x.abs() < 9e15 { Value::from(x as i64) } else { Value::from(x) } }
/// Säubert etwas von drüben. Kennungen bleiben, wie sie sind.
pub(crate) fn soft(s: &Shape, v: Value) -> Option<Value> { Fit { strict: false, id: &mut |_, x| Some(x.to_owned()) }.fit(s, false, Some(v)).ok().flatten() }

/// Mehr als max Zeichen, gezählt wie in JavaScript
fn longer(s: &str, max: usize) -> bool { s.len() > max && s.encode_utf16().count() > max }
pub(crate) fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max { return s; }
    let mut units = 0;
    s.char_indices().find(|(_, c)| { units += c.len_utf16(); units > max }).map_or(s, |(i, _)| &s[..i])
}
fn is_control(c: char) -> bool { matches!(c, '\0'..='\x08' | '\x0b'..='\x1f' | '\x7f'..='\u{9f}') }

/// Dateiname, den Windows, Linux und macOS annehmen, gleich auf welchem davon die Gegenseite läuft: ohne Ordner, Gerätenamen und Zeichen, die die Endung umkehren. Windows zählt 255 Zeichen,
/// Linux 255 Bytes. Gültige Namen bleiben, wie sie sind. Muss in allem `safeName` in Werkbank gleichen, sonst weist der PC ab, was hier als gültig gilt.
pub(crate) fn safe_name(s: &str) -> String {
    let last = s.rsplit(['\\', '/']).next().unwrap_or_default();
    let n: String = last.chars().filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let n = n.trim_end_matches(['.', ' ']);
    if n.is_empty() { return "Datei".into(); }
    let n = if reserved(n) { format!("_{n}") } else { n.to_owned() };
    if n.len() <= 255 { return n; }
    let end = n.rfind('.').map(|i| &n[i..]).filter(|e| (2..=13).contains(&e.encode_utf16().count())).unwrap_or_default();
    let stem = &n[..n.len() - end.len()];
    let short = &stem[..stem.floor_char_boundary(255 - end.len())];
    if end.is_empty() { short.trim_end_matches(['.', ' ']).to_owned() } else { format!("{short}{end}") }
}
fn reserved(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().trim_end_matches(crate::proto::is_space).to_lowercase();
    let port = |p: &str| stem.strip_prefix(p).is_some_and(|r| matches!(r.chars().next(), Some('0'..='9' | '¹' | '²' | '³')) && r.chars().count() == 1);
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") || port("com") || port("lpt")
}
pub(crate) fn is_rel(s: &str) -> bool { !longer(s, 500) && s.split(['\\', '/']).all(|x| x == safe_name(x)) }

/// Meldung einer Gegenstelle. Ein Baustein muss einer sein können.
pub(crate) fn read_msg(v: &Value) -> Option<Msg> {
    const AREAS: [&str; 17] = ["common", "time", "sidebar", "home", "palette", "menus", "session", "project", "browser", "find", "dialogs", "media", "main", "recorder", "remote", "usage", "plan"];
    let word = |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if let Value::String(s) = v { return Some(Msg::Text(cut(s, 2000).to_owned())); }
    let k = v.get("k")?.as_str()?;
    let (area, key) = k.split_once('.')?;
    if !AREAS.contains(&area) || !word(key, 60) { return None; }
    let p = v.get("p").and_then(Value::as_object).into_iter().flatten().take(12).filter(|(k, _)| word(k, 40)).filter_map(|(k, x)| Some((k.clone(), match x {
        Value::String(s) => Param::Text(cut(s, 1000).to_owned()),
        Value::Number(n) => Param::Number(n.as_f64()?),
        _ => return None,
    }))).collect();
    Some(Msg::Key { k: k.to_owned(), p })
}

/* ---------------------------------------------------------------- Methoden */

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join { Sum, List, Newest, /** Fundstellen in Claudes Antworten, siehe [`rank`] */ Best }
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum To {
    /// an die eine Gegenstelle, der die Kennungen gehören
    One,
    /// an alle, die in den Argumenten vorkommen
    Named(Join),
    /// an alle Verbundenen
    All(Join),
}
pub(crate) struct Route {
    /// Was die Gegenstelle dafür erlaubt haben muss
    pub right: Level,
    pub to: To,
    /// Farbe, Anheften und Ausblenden bleiben auf diesem Gerät
    pub view: bool,
    pub args: &'static [Field],
    pub result: Option<Shape>,
}
const fn look(args: &'static [Field], result: Shape) -> Route { Route { right: Level::View, to: To::One, view: false, args, result: Some(result) } }
const fn work(args: &'static [Field]) -> Route { Route { right: Level::Work, to: To::One, view: false, args, result: None } }
const fn get(args: &'static [Field], result: Shape) -> Route { Route { right: Level::Work, to: To::One, view: false, args, result: Some(result) } }
const fn spread(right: Level, to: To, args: &'static [Field], result: Shape) -> Route { Route { right, to, view: false, args, result: Some(result) } }

const COLS: Shape = int(2.0, 2000.0);
pub(crate) const PROMPT: Shape = text(1_000_000);
fn is_time(s: &str) -> bool { matches!(s.as_bytes(), [h @ b'0'..=b'2', n @ b'0'..=b'9', b':', b'0'..=b'5', b'0'..=b'9'] if *h < b'2' || *n < b'4') }
/// Wann ein Zeitplan dran ist, in der Ortszeit des PCs, auf dem er liegt
pub(crate) const CLOCK: Field = f("time", only(5, is_time));
pub(crate) const REPEAT: Field = f("repeat", Shape::One(&["einmal", "taeglich", "werktags", "woechentlich"]));
/// 1 = Montag bis 7 = Sonntag
pub(crate) const DAYS: Shape = Shape::List(&int(1.0, 7.0), 7);
/// Mehr Fundstellen gibt es nie
const MOST: usize = 80;
const PTY: &[Field] = &[f("ptyId", id(Kind::Pty))];
const IDS: Shape = Shape::List(&id(Kind::Session), 5000);
/// Ausgabe, davon Agents, neue Eingabe, aus dem Cache gelesen, in den Cache geschrieben
const TOKENS: Shape = Shape::Full(&int(0.0, 1e15), 5);
/// Mehr Grenzen beantwortet niemand
pub const MAX_EDGES: usize = 400;
pub(crate) const TERM: Shape = Shape::Obj(&[
    f("id", id(Kind::Pty)), f("kind", Shape::One(&["shell", "claude"])), f("sessionId", maybe(Kind::Session)), f("projectId", id(Kind::Project)), f("name", text(1000)), f("icon", text(8)), f("exited", Shape::Flag),
]);
pub(crate) const EXIT: Shape = Shape::Obj(&[f("ptyId", id(Kind::Pty)), f("sessionId", maybe(Kind::Session)), f("code", int(-4_294_967_296.0, 4_294_967_296.0)), f("early", Shape::Flag)]);

use Kind::{Asset, Contact, Entry, Folder, Link, Meeting, Peer, Plan, Project, Pty, Session, Site};
static ROUTES: &[(&str, Route)] = &[
    // pasted: Sie lief schon, und dort war eine Frage offen. Die Nachricht steht nur in der Eingabe
    ("openSession", get(&[f("", Shape::Obj(&[f("sessionId", id(Session)), o("prompt", PROMPT), f("cols", COLS), f("rows", COLS)]))], Shape::Reply(&[f("ptyId", id(Pty)), o("pasted", Shape::Flag)]))),
    ("newSession", get(&[f("", Shape::Obj(&[f("projectId", id(Project)), f("cwd", PATH), o("prompt", PROMPT), f("cols", COLS), f("rows", COLS)]))], Shape::Reply(&[f("ptyId", id(Pty)), f("sessionId", id(Session))]))),
    ("openShell", get(&[f("", Shape::Obj(&[f("projectId", id(Project)), f("cwd", PATH), o("command", text(20_000)), f("cols", COLS), f("rows", COLS)]))], Shape::Reply(PTY))),
    ("park", spread(Level::Work, To::Named(Join::Sum), &[f("", IDS)], int(0.0, 5000.0))),
    ("endExternal", spread(Level::Work, To::Named(Join::List), &[f("", IDS)], IDS)),
    ("terms", spread(Level::View, To::All(Join::List), &[], Shape::List(&TERM, 1000))),
    ("closeTerm", work(&[f("", id(Pty))])),
    ("history", look(&[f("", id(Session)), o("", int(0.0, 1_125_899_906_842_624.0))], HISTORY)),
    // Nur für Subagents, die `history` genannt hat: Eine ältere Gegenstelle nennt keine
    ("agentHistory", look(&[f("", id(Session)), f("", agent()), o("", int(0.0, 1_125_899_906_842_624.0))], HISTORY)),
    ("search", spread(Level::View, To::All(Join::Newest), &[f("", text(1000))], Shape::List(&Shape::Obj(&[f("sessionId", id(Session)), f("text", text(500)), f("at", TIME)]), 200))),
    // exact: Die Wörter stehen genau so hintereinander da. before: history(sessionId, before) endet mit dem Abschnitt, in dem sie stehen
    ("searchAnswers", spread(Level::View, To::All(Join::Best), &[f("", text(1000))], Shape::List(&Shape::Obj(&[f("sessionId", id(Session)), f("text", text(500)), f("at", TIME), f("before", int(0.0, 1_125_899_906_842_624.0)), o("exact", Shape::Flag)]), MOST))),
    // Verbrauch dieses einen PCs zwischen je zwei Grenzen. Wer nur einzelne Projekte zeigt, zählt auch nur die
    ("usage", look(&[f("", maybe(Peer)), f("", Shape::List(&TIME, MAX_EDGES))], Shape::Obj(&[
        f("since", TIME), f("ready", num(0.0, 1.0)), f("bars", Shape::List(&TOKENS, MAX_EDGES)),
        f("projects", Shape::List(&Shape::Obj(&[f("id", maybe(Project)), f("name", text(200)), f("sum", TOKENS)]), 3000)),
        f("sessions", Shape::List(&Shape::Obj(&[f("id", id(Session)), f("projectId", maybe(Project)), f("title", text(1000)), f("sum", TOKENS)]), 100)),
        f("models", Shape::List(&Shape::Obj(&[f("model", text(100)), f("sum", TOKENS)]), 100)),
    ]))),
    ("seen", work(&[f("", id(Session))])),
    ("setKeep", work(&[f("", id(Session)), f("", Shape::Flag)])),
    // Nach dem Limit von selbst weitermachen
    ("setGoOn", get(&[f("", id(Session)), f("", Shape::Flag)], Shape::Reply(&[]))),
    ("moveSession", work(&[f("", id(Session)), f("", id(Project))])),
    ("hideSession", work(&[f("", id(Session))])),
    ("undo", work(&[f("", id(Entry))])),
    ("createProject", get(&[f("", Shape::Obj(&[f("name", text(200)), f("root", id(Folder))]))], id(Project))),
    ("updateProject", Route { view: true, ..work(&[f("", id(Project)), f("", Shape::Obj(&[o("name", text(200)), o("dirs", Shape::List(&PATH, 100))]))]) }),
    ("cwds", get(&[f("", id(Project))], Shape::List(&PATH, 100))),
    ("folders", get(&[f("", Shape::Obj(&[o("projectId", maybe(Project)), o("peerId", maybe(Peer))])), f("", PATH)], Shape::Obj(&[f("dir", PATH), f("parent", PATH), f("dirs", Shape::List(&PATH, 20_000))]))),
    ("assetText", look(&[f("", id(Asset))], LONG)),
    // Legt für Bilder aus dem Chat drüben eine Datei an, darum „arbeiten“
    ("assetFile", get(&[f("", id(Asset)), o("", id(Session))], PATH)),
    ("hideAsset", work(&[f("", id(Asset))])),
    ("saveLink", work(&[f("", Shape::Obj(&[o("id", id(Link)), f("projectId", id(Project)), f("url", TYPED), o("title", text(1000))]))])),
    ("pinLink", work(&[f("", id(Link)), f("", Shape::Flag)])),
    ("removeLink", work(&[f("", id(Link))])),
    ("saveSite", work(&[f("", Shape::Obj(&[o("id", id(Site)), f("projectId", id(Project)), f("name", text(300)), f("url", TYPED), o("password", text(1000))]))])),
    ("removeSite", work(&[f("", id(Site))])),
    ("sitePassword", get(&[f("", id(Site))], text(1000))),
    ("saveContact", work(&[f("", Shape::Obj(&[
        f("id", maybe(Contact)), f("projectId", id(Project)), f("name", text(300)), f("role", text(300)), f("company", text(300)), f("email", text(320)), f("phone", text(100)), f("note", text(20_000)),
    ]))])),
    ("removeContact", work(&[f("", id(Contact))])),
    ("removeMeeting", get(&[f("", id(Meeting))], Shape::Flag)),
    ("savePlan", get(&[f("", Shape::Obj(&[o("id", id(Plan)), f("projectId", id(Project)), f("title", text(200)), f("prompt", PROMPT), CLOCK, REPEAT, o("days", DAYS), o("date", text(10)), f("on", Shape::Flag)]))], Shape::Reply(&[f("id", id(Plan))]))),
    ("setPlan", get(&[f("", id(Plan)), f("", Shape::Flag)], Shape::Reply(&[]))),
    ("removePlan", work(&[f("", id(Plan))])),
    ("meetingProtocol", get(&[f("", id(Meeting))], PATH)),
    ("meetingText", look(&[f("", id(Meeting))], LONG)),
    ("renameMeeting", get(&[f("", id(Meeting)), f("", text(255))], Shape::Reply(&[f("id", id(Meeting))]))),
];
pub(crate) fn route(method: &str) -> Option<&'static Route> { ROUTES.iter().find(|(m, _)| *m == method).map(|(_, r)| r) }

/// Kurznamen aller Gegenstellen, deren Kennungen in den Argumenten stecken; '' steht für eine Kennung ohne
pub(crate) fn peers_in(r: &Route, args: &[Value]) -> Vec<String> {
    let mut at = Vec::new();
    let mut note = |kind: Kind, x: &str| {
        let key = if kind == Kind::Peer { x.get(..10).unwrap_or_default() } else { peer_of(x) }.to_owned();
        if !at.contains(&key) { at.push(key); }
        Some(x.to_owned())
    };
    for (s, v) in r.args.iter().zip(args) { let _ = Fit { strict: false, id: &mut note }.fit(&s.shape, s.opt, Some(v.clone())); }
    at
}
/// Die Argumente, wie sie bei dieser Gegenstelle heißen; Kennungen anderer fallen weg
pub(crate) fn args_for(r: &Route, args: &[Value], peer: &str) -> Result<Vec<Value>, Bad> {
    let mut own = |kind: Kind, x: &str| (kind != Kind::Peer && peer_of(x) == peer).then(|| bare(x).to_owned());
    r.args.iter().enumerate().map(|(i, s)| Ok(Fit { strict: true, id: &mut own }.fit(&s.shape, s.opt, args.get(i).cloned())?.unwrap_or(Value::Null))).collect()
}
/// Prüft, was eine Gegenstelle schickt, und stellt ihren Kurznamen vor jede Kennung. None = unbrauchbar.
pub(crate) fn tag(s: &Shape, peer: &str, v: Value) -> Option<Value> { Fit { strict: false, id: &mut |_, x| Some(with_peer(peer, x)) }.fit(s, false, Some(v)).ok().flatten() }

/// Die Liste, die eine Gegenstelle für einen Aufruf nennen muss: Eine ältere kennt ihn nicht, und gefragt wird sie erst gar nicht
pub(crate) fn needs(method: &str) -> Option<&'static str> { (method == "searchAnswers").then_some("antworten") }

/// Setzt die Antworten mehrerer Gegenstellen zusammen. Eine, die Unsinn schickt, verdirbt nicht die Antwort der anderen.
pub(crate) fn join(how: Join, all: Vec<Value>) -> Value {
    if how == Join::Sum { return all.iter().filter_map(Value::as_i64).sum::<i64>().into(); }
    let many = all.len() > 1;
    let mut flat: Vec<Value> = all.into_iter().filter_map(|v| if let Value::Array(l) = v { Some(l) } else { None }).flatten().collect();
    if matches!(how, Join::Newest | Join::Best) && many {
        flat.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
        flat.truncate(MOST);
    }
    flat.into()
}
/// Was vorne steht: das Jüngste. Wörtlich Gefundenes zählt wie 30 Tage jünger, siehe `rank` in werkbank/src/shared/suche.ts
fn rank(v: &Value) -> f64 { v["at"].as_f64().unwrap_or(0.0) + if v["exact"] == true { 30.0 * 86_400_000.0 } else { 0.0 } }
