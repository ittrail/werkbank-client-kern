//! Erfundene Daten hinter derselben Naht wie die echte Leitung: für Entwicklung, Bildschirmfotos und zum Ausprobieren ohne PC.
//! Alles lässt sich bedienen, nichts geht ins Netz. Die Daten baut `bau/demo.mjs` aus denen des Desktops.
use crate::{
    demo_term::{self as terms, Opening, Pty, To},
    engine::{Body, Engine, Hold, Origin, Pipe, Sent},
    fuzzy::fold,
    plan::next_run,
    rt::{Fut, Leash, now, rt},
    say::cut,
    term::lock,
};
use leitung::{self as l, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::sleep,
};

const DE: &str = include_str!("../../demo/de.json");
const EN: &str = include_str!("../../demo/en.json");
const SITE: &str = include_str!("../../demo/seite.html");
/// Der PC, auf dem am Desktop die eigenen Projekte liegen
const HOME: &str = "eeeeeeeeee";
/// Dieser Proxy verlangt einen Zugangscode. Einer, der mit „falsch“ beginnt, gilt als falsch, jeder andere als richtig
const LOCKED: &str = "https://proxy.example.org";
fn refused(code: Option<&String>) -> Option<Msg> {
    let key = match code {
        None => "remote.relayCodeNeeded",
        Some(c) if c.starts_with("falsch") => "remote.relayCodeWrong",
        // Am echten Proxy gibt es das nur ohne eigenen Code. Hier lässt es sich so ansehen
        Some(c) if c.starts_with("alte-app") => "remote.relayCodeExpired",
        Some(_) => return None,
    };
    Some(Msg::with(key, "host", crate::view::host_of(LOCKED)))
}

macro_rules! data {
    ($name:literal) => {
        &include_bytes!(concat!("../../demo/", $name))[..]
    };
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WPeer {
    id: String,
    name: String,
    color: String,
    status: String,
    since: i64,
    last_seen: i64,
    proxy: String,
    granted: Option<WGranted>,
    /// linux, darwin; fehlt = Windows
    #[serde(default)]
    system: String,
    #[serde(default)]
    can: Vec<String>,
}
#[derive(Deserialize)]
struct WGranted {
    projects: l::Shared,
    level: Level,
    #[serde(default)]
    limits: Option<bool>,
}
#[derive(Deserialize, Clone)]
struct Said {
    role: String,
    text: String,
    ago: i64,
    #[serde(default)]
    tools: u32,
    #[serde(default)]
    images: u32,
    #[serde(default)]
    agents: Vec<Helper>,
    #[serde(default)]
    assets: Vec<String>,
}
/// Ein Subagent. In den Daten heißen seine Zeiten `from` und `to`: Sie stehen relativ zum Ende seiner Sitzung, und `shift` rechnete `at` auf jetzt um
#[derive(Deserialize, serde::Serialize, Clone)]
struct Helper {
    id: String,
    title: String,
    r#type: String,
    model: String,
    #[serde(rename(deserialize = "from"))]
    at: i64,
    #[serde(rename(deserialize = "to"))]
    until: i64,
    state: String,
    steps: u32,
}
#[derive(Deserialize)]
struct Data {
    state: State,
    peers: Vec<WPeer>,
    turns: Vec<Said>,
    /// Der Subagent, der gerade arbeitet, solange die Sitzung es tut
    working: Helper,
    /// Was in den Subagents steht
    threads: HashMap<String, Vec<Said>>,
    screen: String,
    texts: HashMap<String, String>,
    page: String,
    meeting: String,
}
/// Dasselbe Gespräch, mit dem Ende zu dieser Zeit
fn at_end(t: &Said, at: i64) -> Said {
    Said { ago: t.ago - at, agents: t.agents.iter().map(|a| moved(a, at)).collect(), ..t.clone() }
}
fn moved(a: &Helper, by: i64) -> Helper {
    Helper { at: a.at + by, until: a.until + by, ..a.clone() }
}
fn said(t: &Said, files: bool) -> Value {
    json!({ "role": t.role, "text": t.text, "at": -t.ago, "tools": t.tools, "images": t.images, "agents": t.agents, "assets": if files { t.assets.as_slice() } else { &[] } })
}
/// Zeiten stehen in den Daten relativ zu jetzt
fn shift(v: &mut Value, now: i64) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| shift(x, now)),
        Value::Object(o) => {
            for (k, x) in o {
                match x.as_i64() {
                    Some(n) if matches!(k.as_str(), "lastActivity" | "createdAt" | "at" | "startedAt" | "statusAt" | "since" | "lastSeen" | "resets" | "again") => *x = (n + now).into(),
                    _ => shift(x, now),
                }
            }
        }
        _ => {}
    }
}
fn load(en: bool) -> Data {
    let mut v: Value = serde_json::from_str(if en { EN } else { DE }).expect("Beispieldaten");
    shift(&mut v, now());
    let mut data: Data = serde_json::from_value(v).expect("Beispieldaten");
    // Die Läufe stehen in den Daten nur ungefähr. Hier bekommen sie die Zeitpunkte, zu denen sie wirklich dran waren
    let now = now();
    for p in Arc::make_mut(&mut data.state.plans).iter_mut().map(Arc::make_mut) {
        let past: Vec<i64> = std::iter::successors(Some(next_run(p, now - 20 * 86_400_000, offset)), |t| Some(next_run(p, *t, offset))).take_while(|t| *t > 0 && *t < now).collect();
        for (r, at) in p.runs.iter_mut().zip(past.into_iter().rev()) {
            r.at = at;
        }
    }
    edit(&mut data.state.plans, |p| p.on, |p| p.next = next_run(p, now, offset));
    sort_plans(&mut data.state.plans);
    data
}
/// Wie weit die Uhr dieses Geräts da vor UTC geht: Die erfundenen PCs stehen, wo der Mensch ist
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // auf 32 Bit sind beide Zahlen kleiner
fn offset(at: i64) -> i64 {
    let (t, mut tm) = ((at / 1000) as libc::time_t, std::mem::MaybeUninit::<libc::tm>::zeroed());
    // SAFETY: Beide Zeiger gehören zu Werten, die den Aufruf überleben, und ganz aus Nullen ist tm gültig, auch wenn der Aufruf scheitert
    let tm = unsafe {
        libc::localtime_r(&t, tm.as_mut_ptr());
        tm.assume_init()
    };
    tm.tm_gmtoff as i64 * 1000
}
#[cfg(not(unix))]
fn offset(_: i64) -> i64 {
    0
}
/// Wie bei der echten Leitung: was als Nächstes dran ist zuerst, Ausgeschaltetes hinten
fn sort_plans(list: &mut List<Plan>) {
    Arc::make_mut(list).sort_by(|a, b| (a.next == 0, a.next, &a.title, &a.id).cmp(&(b.next == 0, b.next, &b.title, &b.id)));
}

/// Was sich zurückholen lässt
enum Gone {
    Session(Arc<Session>),
    Asset(Arc<Asset>),
    Link(Arc<Link>),
    Site(Arc<Site>),
    Contact(Arc<Contact>),
    Plan(Arc<Plan>),
}
pub struct World {
    pub state: State,
    pub peers: Vec<PeerInfo>,
    pairing: Option<Pairing>,
    name: String,
    /// Namen, die der Mensch vergeben hat, stehen in `peers`; hier die der PCs selbst
    names: HashMap<String, String>,
    bin: HashMap<String, Gone>,
    said: HashMap<String, Vec<Said>>,
    files: HashMap<String, Arc<Vec<u8>>>,
    ptys: HashMap<String, Pty>,
    /// Zugangscodes je Proxy
    codes: HashMap<String, String>,
    count: u32,
}
pub struct Stage {
    pub en: bool,
    many: bool,
    pub world: Mutex<World>,
    pub events: Arc<dyn Events>,
    data: Data,
    scene: String,
}
pub struct Demo {
    stage: Arc<Stage>,
    life: Mutex<Vec<Leash<()>>>,
}
/// Hängt ab, wenn der Wert fällt
pub struct Watch {
    pub id: u64,
    pub to: tokio::sync::mpsc::UnboundedSender<To>,
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.to.send(To::Detach(self.id));
    }
}

/// Ändert alle Treffer; der Rest bleibt dasselbe Arc, wie bei der echten Leitung
fn edit<T: Clone>(list: &mut List<T>, hit: impl Fn(&T) -> bool, f: impl Fn(&mut T)) {
    if list.iter().any(|x| hit(x)) {
        for x in Arc::make_mut(list).iter_mut().filter(|x| hit(x)) {
            f(Arc::make_mut(x));
        }
    }
}
fn push<T: Clone>(list: &mut List<T>, x: impl Into<Arc<T>>) {
    Arc::make_mut(list).insert(0, x.into());
}
fn take<T: Clone>(list: &mut List<T>, hit: impl Fn(&T) -> bool) -> Option<Arc<T>> {
    let i = list.iter().position(|x| hit(x))?;
    Some(Arc::make_mut(list).remove(i))
}
fn retain<T: Clone>(list: &mut List<T>, f: impl Fn(&T) -> bool) {
    if !list.iter().all(|x| f(x)) {
        Arc::make_mut(list).retain(|x| f(x));
    }
}
fn args(v: &Value, i: usize) -> String {
    v[i].as_str().unwrap_or_default().to_string()
}
fn field(v: &Value, name: &str) -> String {
    v[name].as_str().unwrap_or_default().to_string()
}
fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}
/// Erfunden, aber jedes Mal gleich: tagsüber viel, nachts nichts, am Wochenende wenig. Dieselbe Kurve wie in werkbank/src/renderer/demo.ts
fn used(w: &World, peer: &str, edges: &Value) -> Value {
    const HOUR: i64 = 3_600_000;
    let (key, now) = (peer.chars().take(10).collect::<String>(), now());
    let (first, share) = (now - 160 * 24 * HOUR, if key == HOME { 1.0 } else { 0.3 });
    let sum = |n: f64| json!([n.round(), (n * 0.7).round(), (n * 0.02).round(), (n * 150.0).round(), (n * 4.0).round()]);
    let at = |t: i64| {
        // Mitteleuropa genügt für erfundene Zahlen
        let (hour, day) = ((t / HOUR + 1) % 24, (t / (24 * HOUR) + 4) % 7);
        if t < first || t > now || !(7..=21).contains(&hour) { 0.0 } else { (if day % 6 == 0 { 0.2 } else { 1.0 }) * (1.0 + (t as f64 / 7e6).sin()) * 210_000.0 * share }
    };
    let edges: Vec<i64> = edges.as_array().map(|e| e.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
    let bars: Vec<f64> = edges.windows(2).map(|e| (e[0].max(first)..e[1].min(now)).step_by(HOUR as usize).map(at).sum::<f64>().round()).collect();
    let all: f64 = bars.iter().sum();
    let part = |i: usize, of: usize| (all * (of - i) as f64 * 2.0 / (of * (of + 1)) as f64).round();
    let projects: Vec<_> = w.state.projects.iter().filter(|p| l::peer_of(&p.id) == key).collect();
    let sessions: Vec<_> = w.state.sessions.iter().filter(|s| l::peer_of(&s.id) == key).take(20).collect();
    let models = [("claude-opus-5-6", 0.86), ("claude-sonnet-5-6", 0.12), ("claude-haiku-5-5", 0.02)].map(|(m, x)| json!({ "model": m, "sum": sum(all * x) }));
    json!({
        "since": first, "ready": 1, "bars": bars.iter().map(|n| sum(*n)).collect::<Vec<_>>(),
        "projects": projects.iter().enumerate().map(|(i, p)| json!({ "id": p.id, "name": p.name, "sum": sum(part(i, projects.len())) })).collect::<Vec<_>>(),
        "sessions": sessions.iter().enumerate().map(|(i, s)| json!({ "id": s.id, "projectId": s.project_id, "title": s.title, "sum": sum(part(i, sessions.len()) * 0.9) })).collect::<Vec<_>>(),
        "models": models,
    })
}
/// Ausschnitt rund um die Fundstelle, und ob die Frage wörtlich dasteht. Wie `excerpt` in werkbank/src/shared/suche.ts
fn excerpt(text: &str, words: &[String]) -> Option<(String, bool)> {
    let all = fold(text);
    if words.is_empty() || !words.iter().all(|w| all.contains(w.as_str())) {
        return None;
    }
    let plain: Vec<char> = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    // Zu jedem Byte des Gefalteten die Stelle, von der es kommt
    let (mut low, mut at) = (String::new(), Vec::new());
    for (i, c) in plain.iter().enumerate() {
        low += &fold(c.encode_utf8(&mut [0; 4]));
        at.resize(low.len(), i);
    }
    let whole = low.find(&words.join(" "));
    let hit = at[whole.or_else(|| low.find(&words[0]))?];
    let mut from = hit.saturating_sub(60);
    if from > 0 && let Some(gap) = plain[from..hit].iter().position(|c| *c == ' ') {
        from += gap + 1;
    }
    let to = plain.len().min(from + 220);
    let part: String = plain[from..to].iter().collect();
    Some((format!("{}{part}{}", if from > 0 { "… " } else { "" }, if to < plain.len() { " …" } else { "" }), whole.is_some() && words.len() > 1))
}
fn no(key: &str) -> Fail {
    Msg::new(key).into()
}
pub fn join(dir: &str, name: &str) -> String {
    let c = if dir.starts_with('/') { '/' } else { '\\' };
    format!("{}{c}{name}", dir.trim_end_matches(c))
}
fn peer(x: WPeer) -> PeerInfo {
    PeerInfo {
        key: x.id.chars().take(10).collect(),
        id: x.id,
        name: x.name,
        color: x.color,
        status: match x.status.as_str() {
            "verbunden" => PeerStatus::Connected,
            "verbindet" => PeerStatus::Connecting,
            "versionen" => PeerStatus::Versions,
            "getrennt" => PeerStatus::Removed,
            _ => PeerStatus::Offline,
        },
        since: x.since,
        last_seen: x.last_seen,
        proxy: x.proxy,
        proxy_error: None,
        proxy_locked: false,
        granted: x.granted.map(|g| Granted { projects: g.projects, level: g.level, limits: g.limits }),
        version: "1.0.0".into(),
        said_removed: false,
        os: match x.system.as_str() {
            "linux" => Os::Linux,
            "darwin" => Os::Macos,
            _ => Os::Windows,
        },
        can: x.can,
        indexing: 1.0,
    }
}

impl World {
    pub fn session(&mut self, id: &str, f: impl Fn(&mut Session)) {
        edit(&mut self.state.sessions, |s| s.id == id, f);
        self.sort();
    }
    fn sort(&mut self) {
        if !self.state.sessions.is_sorted_by(|a, b| a.last_activity >= b.last_activity) {
            Arc::make_mut(&mut self.state.sessions).sort_by_key(|s| -s.last_activity);
        }
        let mut last: HashMap<&str, i64> = HashMap::new();
        for s in self.state.sessions.iter() {
            last.entry(&s.project_id).or_insert(s.last_activity);
        }
        let last: HashMap<String, i64> = last.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        edit(&mut self.state.projects, |p| last.get(&p.id).is_some_and(|t| *t > p.last_activity), |p| p.last_activity = last[&p.id]);
        if !self.state.projects.is_sorted_by(|a, b| a.last_activity >= b.last_activity) {
            Arc::make_mut(&mut self.state.projects).sort_by_key(|p| -p.last_activity);
        }
    }
    fn next(&mut self, id: &str, kind: &str) -> String {
        self.count += 1;
        l::with_peer(l::peer_of(id), &format!("{kind}-{}", self.count))
    }
    /// Alles, was nicht zu diesen PCs gehört, verschwindet
    fn only(&mut self, keep: impl Fn(&str) -> bool) {
        let s = &mut self.state;
        let k = |id: &str| keep(l::peer_of(id));
        retain(&mut s.projects, |x| k(&x.id));
        retain(&mut s.sessions, |x| k(&x.id));
        retain(&mut s.assets, |x| k(&x.id));
        retain(&mut s.links, |x| k(&x.id));
        retain(&mut s.sites, |x| k(&x.id));
        retain(&mut s.contacts, |x| k(&x.id));
        retain(&mut s.apps, |x| k(&x.id));
        retain(&mut s.scripts, |x| k(&x.project_id));
        retain(&mut s.meetings, |x| k(&x.id));
        retain(&mut s.plans, |x| k(&x.id));
        self.peers.retain(|p| keep(&p.key));
        self.ptys.retain(|id, _| keep(l::peer_of(id)));
    }
    fn away(&mut self, key: &str) {
        let here = |id: &str| l::peer_of(id) == key;
        for p in self.peers.iter_mut().filter(|p| p.key == key) {
            p.status = PeerStatus::Offline;
            p.last_seen = now() - 2 * 3_600_000;
        }
        edit(&mut self.state.projects, |p| here(&p.id), |p| p.offline = true);
        // Was dort gerade läuft, weiß jetzt niemand
        edit(&mut self.state.sessions, |s| here(&s.id), |s| (s.live, s.pty_id, s.attention) = (None, None, None));
        retain(&mut self.state.apps, |a| !here(&a.id));
        self.ptys.retain(|id, _| !here(id));
    }
    fn may(&self, id: &str, work: bool) -> Result<()> {
        let Some(p) = self.peers.iter().find(|p| p.key == l::peer_of(id)) else { return Err(no("remote.errRefused")) };
        if p.status != PeerStatus::Connected {
            return Err(Msg::with("remote.errOffline", "name", p.name.as_str()).into());
        }
        if work && p.granted.is_none_or(|g| g.level != Level::Work) {
            return Err(no("remote.errRight"));
        }
        Ok(())
    }
}

impl Stage {
    pub fn l<'a>(&self, de: &'a str, en: &'a str) -> &'a str {
        if self.en { en } else { de }
    }
    pub fn edit<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        let out = f(&mut lock(&self.world));
        self.events.changed();
        out
    }
    /// Wie auf jeder neuen Leitung: die ganze Liste je PC, der da ist
    fn list(&self) {
        let w = lock(&self.world);
        let all: Vec<_> = w.peers.iter().filter(|p| p.status == PeerStatus::Connected).map(|p| (p.key.clone(), w.ptys.values().map(|t| t.info.clone()).filter(|t| l::peer_of(&t.id) == p.key).collect())).collect();
        drop(w);
        all.into_iter().for_each(|(peer, list)| self.events.terms(&peer, list));
    }
    pub fn say(&self, session: &str, you: bool, text: &str, tools: u32) {
        let mut w = lock(&self.world);
        let mut turns = w.said.remove(session).unwrap_or_else(|| self.turns(&w, session));
        turns.push(Said { role: if you { "du" } else { "claude" }.into(), text: text.into(), ago: -now(), tools, images: 0, agents: Vec::new(), assets: Vec::new() });
        w.said.insert(session.into(), turns);
    }
    /// Verlauf aus der Vorlage; `ago` ist hier der negative Zeitpunkt, damit beides in ein Feld passt
    fn turns(&self, w: &World, session: &str) -> Vec<Said> {
        let Some(s) = w.state.sessions.iter().find(|s| s.id == session) else { return Vec::new() };
        let mut out: Vec<Said> = self.data.turns.iter().map(|t| at_end(t, s.last_activity)).map(|t| Said { text: if t.text.is_empty() { s.last_prompt.clone() } else { t.text }, ..t }).collect();
        if self.many && session.ends_with("~demo-1") {
            // Ein Verlauf, wie er nach Wochen aussieht
            let mut long = Vec::with_capacity(2000);
            for i in 0..1996 {
                let t = &self.data.turns[i % 4];
                let mut text = if t.text.is_empty() { s.last_prompt.clone() } else { t.text.clone() };
                if i == FAR_BACK {
                    text += self.l("\n\nStütze 9 hat einen **neuen Blitzableiter** bekommen. Das Prüfprotokoll liegt bei den Unterlagen.", "\n\nTower 9 has a **new lightning rod**. The inspection report is with the documents.");
                }
                long.push(Said { text: format!("{text}{}", if i % 2 == 0 { format!(" ({})", i / 2 + 1) } else { String::new() }), ago: (1996 - i as i64) * 420_000 + 3_600_000 - s.last_activity, agents: Vec::new(), assets: Vec::new(), ..t.clone() });
            }
            long.append(&mut out);
            out = long;
        }
        out
    }
    /// Fundstellen in Claudes Antworten auf den PCs, die es können: je Sitzung die drei jüngsten, zusammen höchstens 80
    fn answers(&self, w: &World, q: &str) -> Vec<Value> {
        let mut words: Vec<String> = Vec::new();
        for x in fold(q).split_whitespace().take(12) {
            if !words.iter().any(|w| w == x) {
                words.push(x.into());
            }
        }
        // Fast alle Verläufe sind die Vorlage: Die ist einmal durchsucht, auch bei 3000 Sitzungen
        let find = |turns: &[Said]| -> Vec<(usize, String, bool)> {
            turns.iter().enumerate().rev().filter(|(_, t)| t.role == "claude").filter_map(|(i, t)| excerpt(&t.text, &words).map(|(text, exact)| (i, text, exact))).take(3).collect()
        };
        let (usual, mut out) = (find(&self.data.turns), Vec::new());
        for s in w.state.sessions.iter().filter(|s| w.peers.iter().any(|p| p.key == l::peer_of(&s.id) && p.status == PeerStatus::Connected && p.can.iter().any(|c| c == "antworten"))) {
            let own = w.said.get(&s.id).cloned().or_else(|| (self.many && s.id.ends_with("~demo-1")).then(|| self.turns(w, &s.id)));
            let hits = own.as_deref().map(find);
            for (i, text, exact) in hits.as_ref().unwrap_or(&usual) {
                let turns = own.as_deref().unwrap_or(&self.data.turns);
                // Bis zur nächsten eigenen Nachricht: So endet der Abschnitt mit der Fundstelle
                let before = turns[*i..].iter().position(|t| t.role == "du").map_or(turns.len(), |n| i + n);
                let at = if own.is_some() { -turns[*i].ago } else { s.last_activity - turns[*i].ago };
                out.push((at + if *exact { 30 * 86_400_000 } else { 0 }, json!({ "sessionId": s.id, "text": text, "at": at, "before": before, "exact": exact })));
            }
        }
        out.sort_by_key(|x| -x.0);
        out.into_iter().take(80).map(|x| x.1).collect()
    }
    /// Dazu Sitzung (leer bei einer Eingabezeile), Projekt und Ordner
    fn pty(self: &Arc<Self>, w: &mut World, id: &str, (session, project, cwd): (&str, &str, &str), size: (u16, u16), how: Opening) {
        let (pc, os) = w.peers.iter().find(|p| p.key == l::peer_of(id)).map_or((String::new(), Os::Windows), |p| (p.name.clone(), p.os));
        let shell = matches!(how, Opening::Shell(_));
        let info = TermInfo {
            id: id.into(),
            kind: if shell { TermKind::Shell } else { TermKind::Claude },
            session_id: session.into(),
            project_id: project.into(),
            name: if !shell { "" } else if os == Os::Windows { "PowerShell" } else { "bash" }.into(),
            icon: if shell { String::new() } else { "✳".into() },
            exited: false,
        };
        w.ptys.insert(id.into(), Pty::open(Arc::downgrade(self), info, cwd.into(), (pc, os), size, how));
    }
    fn screen(&self) -> Vec<String> {
        self.data.screen.split("\r\n").map(String::from).collect()
    }
    /// Startet die Terminals, die am Anfang schon laufen
    fn open_ptys(self: &Arc<Self>, w: &mut World) {
        let list: Vec<Arc<Session>> = w.state.sessions.iter().filter(|s| s.pty_id.is_some()).cloned().collect();
        for s in list {
            let id = s.pty_id.clone().unwrap_or_default();
            if w.ptys.contains_key(&id) {
                continue;
            }
            let (how, size) = match (l::peer_of(&id), l::bare(&id)) {
                (_, "demo-pty") => (Opening::Busy(self.screen()), (112, 34)),
                (HOME, "demo-pty-2") => (Opening::Asking, (112, 34)),
                (_, "film-pty") => (Opening::Film(self.screen()), (96, 34)),
                _ => (Opening::Ready(self.turns(w, &s.id).iter().map(|t| (t.role == "du", t.text.clone())).collect()), (112, 34)),
            };
            self.pty(w, &id, (&s.id, &s.project_id, &s.cwd), size, how);
        }
    }

    /* ------------------------------------------------------------ Aufrufe */

    fn call(self: &Arc<Self>, method: &str, v: &Value) -> Result<Value> {
        let (a, b) = (args(v, 0), args(v, 1));
        let mut world = lock(&self.world);
        let w = &mut *world;
        let read = matches!(method, "history" | "agentHistory" | "assetText" | "meetingText" | "assetFile" | "cwds" | "terms" | "search" | "searchAnswers");
        let o = &v[0];
        let to = [&a, &field(o, "sessionId"), &field(o, "projectId"), &field(o, "id"), &field(o, "root"), &strings(o).first().cloned().unwrap_or_default()].into_iter().find(|x| !l::peer_of(x).is_empty()).cloned().unwrap_or_default();
        if !to.is_empty() {
            w.may(&to, !read)?;
        }
        let size = (o["cols"].as_u64().unwrap_or(80) as u16, o["rows"].as_u64().unwrap_or(24) as u16);
        let project = |w: &World, id: &str| w.state.projects.iter().find(|p| p.id == id).cloned().ok_or_else(|| no("remote.errRefused"));
        Ok(match method {
            "terms" => json!(w.ptys.values().map(|p| &p.info).collect::<Vec<_>>()),
            "openSession" => {
                let id = field(o, "sessionId");
                let s = w.state.sessions.iter().find(|s| s.id == id).cloned().ok_or_else(|| no("remote.errRefused"))?;
                if let Some(pty) = &s.pty_id {
                    return Ok(json!({ "ok": true, "ptyId": pty }));
                }
                let pty = w.next(&id, "pty");
                let mut old: Vec<(bool, String)> = w.said.get(&id).cloned().unwrap_or_else(|| self.turns(w, &id)).iter().map(|t| (t.role == "du", t.text.clone())).collect();
                old.drain(..old.len().saturating_sub(8));
                self.pty(w, &pty, (&id, &s.project_id, &s.cwd), size, Opening::Woken(old, field(o, "prompt")));
                let live = Live { status: LiveStatus::Starting, waiting_for: None, place: Place::Here, started_at: now(), status_at: now(), mem_mb: Some(290.0) };
                w.session(&id, |s| (s.pty_id, s.live, s.attention) = (Some(pty.clone()), Some(live.clone()), None));
                json!({ "ok": true, "ptyId": pty })
            }
            "newSession" => {
                let p = project(w, &field(o, "projectId"))?;
                let (id, pty, prompt, cwd) = (w.next(&p.id, "demo-neu"), w.next(&p.id, "pty"), field(o, "prompt"), field(o, "cwd"));
                let title: String = if prompt.is_empty() { self.l("Neue Sitzung", "New session").into() } else { prompt.lines().next().unwrap_or_default().chars().take(60).collect() };
                push(&mut w.state.sessions, Session {
                    id: id.clone(), project_id: p.id.clone(), cwd: if cwd.is_empty() { p.root.clone() } else { cwd.clone() }, title, icon: "✳".into(), last_prompt: prompt.clone(), last_activity: now(), created_at: now(), pty_id: Some(pty.clone()), keep: false,
                    live: Some(Live { status: LiveStatus::Starting, waiting_for: None, place: Place::Here, started_at: now(), status_at: now(), mem_mb: Some(290.0) }), attention: None, limit: None,
                });
                w.said.insert(id.clone(), Vec::new());
                self.pty(w, &pty, (&id, &p.id, if cwd.is_empty() { &p.root } else { &cwd }), size, Opening::Woken(Vec::new(), prompt));
                w.sort();
                json!({ "ok": true, "ptyId": pty, "sessionId": id })
            }
            "openShell" => {
                let p = project(w, &field(o, "projectId"))?;
                let (pty, cwd) = (w.next(&p.id, "shell"), field(o, "cwd"));
                self.pty(w, &pty, ("", &p.id, if cwd.is_empty() { &p.root } else { &cwd }), size, Opening::Shell(field(o, "command")));
                json!({ "ok": true, "ptyId": pty })
            }
            "closeTerm" => {
                w.ptys.remove(&a);
                let gone = w.state.sessions.iter().find(|s| s.pty_id.as_deref() == Some(&a)).map(|s| s.id.clone());
                if let Some(id) = gone {
                    w.session(&id, |s| (s.pty_id, s.live, s.attention) = (None, None, None));
                }
                Value::Null
            }
            "park" | "endExternal" => {
                let want = if method == "park" { Place::Here } else { Place::External };
                // Wer gerade arbeitet, bleibt
                let done: Vec<String> = strings(o).into_iter().filter(|id| w.state.sessions.iter().any(|s| s.id == *id && s.live.as_ref().is_some_and(|x| x.place == want && !matches!(x.status, LiveStatus::Busy | LiveStatus::Starting | LiveStatus::Shell)))).collect();
                for id in &done {
                    if let Some(pty) = w.state.sessions.iter().find(|s| s.id == *id).and_then(|s| s.pty_id.clone()) {
                        w.ptys.remove(&pty);
                    }
                    w.session(id, |s| (s.pty_id, s.live, s.attention) = (None, None, None));
                }
                if method == "park" { json!(done.len()) } else { json!(done) }
            }
            "history" => {
                let all = w.said.get(&a).cloned().unwrap_or_else(|| self.turns(w, &a));
                let end = v[1].as_u64().map_or(all.len(), |n| (n as usize).min(all.len()));
                let from = end.saturating_sub(60);
                let (s, first) = (w.state.sessions.iter().find(|s| s.id == a), w.state.projects.first().map(|p| p.id.as_str()));
                // Die Dateien gehören zum ersten Projekt, die anderen Verläufe sind nur nachgemacht
                let turns: Vec<Value> = all[from..end].iter().map(|t| said(t, s.is_some_and(|s| Some(s.project_id.as_str()) == first))).collect();
                // Was gerade geschieht, steht nur am Ende
                let busy = end == all.len() && s.is_some_and(|s| s.live.as_ref().is_some_and(|l| l.status == LiveStatus::Busy));
                if busy { json!({ "turns": turns, "before": from, "now": { "at": now() - 40_000, "tools": 3, "agents": [moved(&self.data.working, now())] } }) } else { json!({ "turns": turns, "before": from }) }
            }
            "agentHistory" => {
                let done = w.state.sessions.iter().find(|s| s.id == a && b != self.data.working.id);
                let at = done.map_or_else(now, |s| s.last_activity);
                let turns: Vec<Value> = self.data.threads.get(&b).into_iter().flatten().map(|t| said(&at_end(t, at), false)).collect();
                json!({ "turns": turns, "before": 0 })
            }
            "search" => {
                let words: Vec<String> = a.to_lowercase().split_whitespace().map(String::from).collect();
                let far: Vec<&str> = w.peers.iter().filter(|p| p.status == PeerStatus::Connected).map(|p| p.key.as_str()).collect();
                let hits: Vec<Value> = w.state.sessions.iter().filter(|s| !words.is_empty() && far.contains(&l::peer_of(&s.id)) && words.iter().all(|x| s.last_prompt.to_lowercase().contains(x) || s.title.to_lowercase().contains(x))).take(100).map(|s| json!({ "sessionId": s.id, "text": s.last_prompt, "at": s.last_activity })).collect();
                json!(hits)
            }
            "searchAnswers" => json!(self.answers(w, &a)),
            "usage" => used(w, &a, &v[1]),
            "seen" => {
                w.session(&a, |s| s.attention = None);
                Value::Null
            }
            "setKeep" => {
                let keep = v[1].as_bool().unwrap_or_default();
                w.session(&a, |s| s.keep = keep);
                Value::Null
            }
            "setGoOn" => {
                let on = v[1].as_bool().unwrap_or_default();
                if !w.state.sessions.iter().any(|s| s.id == a && s.limit.is_some()) {
                    return Err(no("plan.notStopped"));
                }
                w.session(&a, |s| {
                    if let Some(x) = &mut s.limit {
                        x.again = on.then(|| x.resets.max(now()) + 3 * 60_000);
                    }
                });
                json!({ "ok": true })
            }
            "savePlan" => {
                let mut x = json!({ "id": "", "days": [], "date": "", "next": 0, "runs": [] });
                if let (Some(x), Some(o)) = (x.as_object_mut(), o.as_object()) {
                    x.extend(o.clone());
                }
                let mut p: Plan = serde_json::from_value(x).map_err(|_| no("remote.errFailed"))?;
                if p.title.is_empty() {
                    p.title = cut(p.prompt.trim().lines().next().unwrap_or_default(), 100);
                }
                p.next = if p.on { next_run(&p, now(), offset) } else { 0 };
                if p.on && p.next == 0 {
                    return Err(no("plan.past"));
                }
                match take(&mut w.state.plans, |x| x.id == p.id) {
                    Some(old) => p.runs = old.runs.clone(),
                    None => p.id = w.next(&p.project_id, "z"),
                }
                let id = p.id.clone();
                push(&mut w.state.plans, p);
                sort_plans(&mut w.state.plans);
                json!({ "ok": true, "id": id })
            }
            "setPlan" => {
                let on = v[1].as_bool().unwrap_or_default();
                let next = w.state.plans.iter().find(|p| p.id == a).map(|p| if on { next_run(p, now(), offset) } else { 0 }).ok_or_else(|| no("plan.gone"))?;
                if on && next == 0 {
                    return Err(no("plan.past"));
                }
                edit(&mut w.state.plans, |p| p.id == a, |p| (p.on, p.next) = (on, next));
                sort_plans(&mut w.state.plans);
                json!({ "ok": true })
            }
            "removePlan" => {
                if let Some(x) = take(&mut w.state.plans, |s| s.id == a) {
                    w.bin.insert(a, Gone::Plan(x));
                }
                Value::Null
            }
            "moveSession" => {
                if l::peer_of(&a) != l::peer_of(&b) {
                    return Err(no("remote.errMixed"));
                }
                w.session(&a, |s| s.project_id = b.clone());
                Value::Null
            }
            "hideSession" => {
                if let Some(x) = take(&mut w.state.sessions, |s| s.id == a) {
                    w.bin.insert(a, Gone::Session(x));
                }
                Value::Null
            }
            "hideAsset" => {
                if let Some(x) = take(&mut w.state.assets, |s| s.id == a) {
                    w.bin.insert(a, Gone::Asset(x));
                }
                Value::Null
            }
            "removeLink" => {
                if let Some(x) = take(&mut w.state.links, |s| s.id == a) {
                    w.bin.insert(a, Gone::Link(x));
                }
                Value::Null
            }
            "removeSite" => {
                if let Some(x) = take(&mut w.state.sites, |s| s.id == a) {
                    w.bin.insert(a, Gone::Site(x));
                }
                Value::Null
            }
            "removeContact" => {
                if let Some(x) = take(&mut w.state.contacts, |s| s.id == a) {
                    w.bin.insert(a, Gone::Contact(x));
                }
                Value::Null
            }
            "undo" => {
                match w.bin.remove(&a) {
                    Some(Gone::Session(x)) => push(&mut w.state.sessions, x),
                    Some(Gone::Asset(x)) => push(&mut w.state.assets, x),
                    Some(Gone::Link(x)) => push(&mut w.state.links, x),
                    Some(Gone::Site(x)) => push(&mut w.state.sites, x),
                    Some(Gone::Contact(x)) => push(&mut w.state.contacts, x),
                    Some(Gone::Plan(x)) => {
                        push(&mut w.state.plans, x);
                        sort_plans(&mut w.state.plans);
                    }
                    None => {}
                }
                Arc::make_mut(&mut w.state.assets).sort_by_key(|x| -x.at);
                Arc::make_mut(&mut w.state.links).sort_by_key(|x| -x.at);
                w.sort();
                Value::Null
            }
            "createProject" => {
                let (root, name) = (l::bare(&field(o, "root")).to_string(), field(o, "name"));
                let id = l::with_peer(l::peer_of(&to), &root.to_lowercase());
                if let Some(p) = w.state.projects.iter().find(|p| p.id == id) {
                    return Ok(json!(p.id));
                }
                let peer = w.peers.iter().find(|p| p.key == l::peer_of(&to)).map(|p| p.id.clone()).unwrap_or_default();
                let mark: String = name.chars().filter(|c| c.is_alphanumeric()).take(2).collect::<String>().to_uppercase();
                push(&mut w.state.projects, Project { id: id.clone(), name, root, dirs: Vec::new(), hue: (id.len() % 12) as u8, mark, pinned: false, hidden: false, last_activity: now(), level: Level::Work, peer, offline: false });
                json!(id)
            }
            "updateProject" => {
                let c = &v[1];
                edit(&mut w.state.projects, |p| p.id == a, |p| {
                    if let Some(x) = c["name"].as_str() {
                        p.name = x.into();
                    }
                    if c["dirs"].is_array() {
                        p.dirs = strings(&c["dirs"]);
                    }
                    if let Some(x) = c["hue"].as_u64() {
                        p.hue = (x % 12) as u8;
                    }
                    p.pinned = c["pinned"].as_bool().unwrap_or(p.pinned);
                    p.hidden = c["hidden"].as_bool().unwrap_or(p.hidden);
                });
                Value::Null
            }
            "cwds" => {
                let p = project(w, &a)?;
                json!([p.root.clone(), join(&p.root, "server"), join(&p.root, "web"), join(&p.root, self.l("bericht", "report"))])
            }
            "folders" => {
                let root = project(w, &field(o, "projectId")).map(|p| p.root.clone()).unwrap_or_default();
                let peer = w.peers.iter().find(|p| p.id == field(o, "peerId"));
                if let Some(p) = peer {
                    w.may(&l::with_peer(&p.key, "x"), true)?;
                }
                // Unter Linux beginnt alles bei /, Laufwerke gibt es nur unter Windows
                let top = if peer.is_some_and(|p| p.os != Os::Windows) { "/" } else { "" };
                let at = [b, root.clone(), top.into()].into_iter().find(|x| !x.is_empty()).unwrap_or_default();
                let sub = match at.as_str() {
                    "/" => "home srv var",
                    "/srv" => self.l("fuhrpark lohnzettel pausenplan", "break-plan payslips vehicle-fleet"),
                    "" => "C:\\ D:\\",
                    "C:\\" => self.l("Daten Projects Users", "Data Projects Users"),
                    "D:\\" => self.l("Archiv Musik", "Archive Music"),
                    x if x.ends_with("Projects") => self.l("drehbank fuhrpark lohnzettel pausenplan", "break-plan lathe payslips vehicle-fleet"),
                    x if x == root => self.l("belege karten server web", "maps receipts server web"),
                    _ => "",
                };
                let parent = match at.trim_end_matches('\\').rfind(['\\', '/']) {
                    Some(0) if at.len() > 1 => "/".into(),
                    Some(0) => String::new(),
                    Some(i) if i <= 2 => at[..3].to_string(),
                    Some(i) => at[..i].to_string(),
                    None => String::new(),
                };
                json!({ "dir": at, "parent": parent, "dirs": sub.split_whitespace().map(|x| if at.is_empty() { x.to_string() } else { join(&at, x) }).collect::<Vec<_>>() })
            }
            "assetText" => {
                let asset = w.state.assets.iter().find(|x| x.id == a).ok_or_else(|| no("remote.errRefused"))?;
                let name = l::bare(&a).split('-').next().unwrap_or_default();
                match (self.data.texts.get(name), w.files.get(&a)) {
                    (Some(t), _) => json!(t),
                    (None, Some(f)) => json!(String::from_utf8_lossy(f)),
                    (None, None) if asset.kind == AssetKind::Html => json!(self.data.page),
                    (None, None) => json!(self.data.turns[1].text),
                }
            }
            "assetFile" => json!(w.state.assets.iter().find(|x| x.id == a).ok_or_else(|| no("remote.errRefused"))?.path),
            "saveLink" => {
                let (id, url, title) = (field(o, "id"), web(&field(o, "url"))?, field(o, "title"));
                if id.is_empty() {
                    let id = w.next(&to, "l");
                    push(&mut w.state.links, Link { id, project_id: field(o, "projectId"), url, title, pinned: true, manual: true, by: By::You, at: now(), session_id: None });
                } else {
                    edit(&mut w.state.links, |x| x.id == id, |x| (x.url, x.title) = (url.clone(), title.clone()));
                }
                json!({ "ok": true })
            }
            "pinLink" => {
                let yes = v[1].as_bool().unwrap_or_default();
                edit(&mut w.state.links, |x| x.id == a, |x| x.pinned = yes);
                Value::Null
            }
            "saveSite" => {
                let (id, url, name, pw) = (field(o, "id"), web(&field(o, "url"))?, field(o, "name"), o["password"].as_str());
                if id.is_empty() {
                    let id = w.next(&to, "w");
                    let host = crate::view::host_of(&url);
                    push(&mut w.state.sites, Site { id, project_id: field(o, "projectId"), name, url, domains: vec![host], is_protected: pw.is_some_and(|x| !x.is_empty()), has_password: pw.is_some_and(|x| !x.is_empty()), edit_url: String::new(), at: now(), manual: true });
                } else {
                    edit(&mut w.state.sites, |x| x.id == id, |x| {
                        (x.url, x.name) = (url.clone(), name.clone());
                        if let Some(p) = pw {
                            (x.has_password, x.is_protected) = (!p.is_empty(), !p.is_empty());
                        }
                    });
                }
                json!({ "ok": true })
            }
            "sitePassword" => json!(self.l("nur-ein-beispiel", "just-an-example")),
            "saveContact" => {
                let mut c: Contact = serde_json::from_value(o.clone()).map_err(|_| no("remote.errFailed"))?;
                if c.id.is_empty() {
                    c.id = w.next(&c.project_id, "c");
                }
                retain(&mut w.state.contacts, |x| x.id != c.id);
                push(&mut w.state.contacts, c);
                Value::Null
            }
            "meetingText" => json!(self.data.meeting),
            "meetingProtocol" => {
                let m = w.state.meetings.iter().find(|m| m.id == a).ok_or_else(|| no("remote.errRefused"))?;
                json!(join(self.l("C:\\Users\\du\\Werkbank\\Meetings", "C:\\Users\\you\\Werkbank\\Meetings"), &format!("{}\\PROTOKOLL.md", m.name)))
            }
            "renameMeeting" => {
                edit(&mut w.state.meetings, |m| m.id == a, |m| m.name = b.clone());
                json!({ "ok": true, "id": a })
            }
            "removeMeeting" => json!(take(&mut w.state.meetings, |m| m.id == a).is_some()),
            _ => return Err(no("remote.errFailed")),
        })
    }

    /* ------------------------------------------------------------ Dateien */

    fn bytes(&self, kind: FileKind, id: &str, rel: Option<&str>) -> Result<(Source, &'static str)> {
        let w = lock(&self.world);
        w.may(id, false)?;
        let of = |b: &'static [u8], mime| Ok((Source::Still(b), mime));
        if kind == FileKind::Meeting {
            return match rel.unwrap_or_default() {
                "mic.wav" => Ok((Source::Tone(0), "audio/wav")),
                "system.wav" => Ok((Source::Tone(1), "audio/wav")),
                "v.mp4" => of(data!("dateien/video.mp4"), "video/mp4"),
                "shot1.png" => of(data!("bilder/shot1.jpg"), "image/jpeg"),
                "shot2.png" => of(data!("bilder/shot2.jpg"), "image/jpeg"),
                _ => Err(no("remote.errRefused")),
            };
        }
        if let Some(f) = w.files.get(id) {
            return Ok((Source::Own(f.clone()), mime(id, &w)));
        }
        let asset = w.state.assets.iter().find(|a| a.id == id).ok_or_else(|| no("remote.errRefused"))?;
        let name = l::bare(id).split('-').next().unwrap_or_default();
        match (name, asset.kind) {
            ("d1", _) => of(data!("bilder/leitstand.jpg"), "image/jpeg"),
            ("d2", _) => of(data!("bilder/stuetze.jpg"), "image/jpeg"),
            ("d3", _) => of(data!("bilder/trasse.jpg"), "image/jpeg"),
            ("d4", _) => of(data!("bilder/schaltschrank.jpg"), "image/jpeg"),
            ("d9", _) => of(data!("bilder/eiche.jpg"), "image/jpeg"),
            ("d10", _) => of(data!("bilder/front.jpg"), "image/jpeg"),
            ("d12", _) => of(data!("bilder/startband.jpg"), "image/jpeg"),
            ("d13", _) => of(data!("bilder/hafen.jpg"), "image/jpeg"),
            ("d5", _) if self.en => of(data!("dateien/schicht.en.pdf"), "application/pdf"),
            ("d5", _) => of(data!("dateien/schicht.de.pdf"), "application/pdf"),
            ("d15", _) if self.en => of(data!("dateien/touren.en.pdf"), "application/pdf"),
            ("d15", _) => of(data!("dateien/touren.de.pdf"), "application/pdf"),
            (_, AssetKind::Office) => of(if self.en { data!("dateien/uebergabe.en.docx") } else { data!("dateien/uebergabe.de.docx") }, "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            (_, AssetKind::Html) => Ok((Source::Own(Arc::new(self.data.page.clone().into_bytes())), "text/html")),
            (_, AssetKind::Image) => of(data!("bilder/trasse.jpg"), "image/jpeg"),
            (n, _) => Ok((Source::Own(Arc::new(self.data.texts.get(n).unwrap_or(&self.data.turns[1].text).clone().into_bytes())), "text/plain; charset=utf-8")),
        }
    }
}
fn mime(id: &str, w: &World) -> &'static str {
    let name = w.state.assets.iter().find(|a| a.id == id).map(|a| a.name.to_lowercase()).unwrap_or_default();
    match name.rsplit('.').next().unwrap_or_default() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "pdf" => "application/pdf",
        "mp4" | "mov" => "video/mp4",
        _ => "application/octet-stream",
    }
}
fn web(url: &str) -> Result<String> {
    let url = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
    if crate::view::host_of(&url).contains('.') || url.contains("://localhost") { Ok(url) } else { Err(no("remote.errFailed")) }
}
#[derive(Clone)]
enum Source {
    Still(&'static [u8]),
    Own(Arc<Vec<u8>>),
    /// Tonspur, gerechnet statt gespeichert: Eine Dreiviertelstunde wäre sonst größer als die ganze App
    Tone(u64),
}
const HZ: u64 = 8000;
const TONE: u64 = 2534 * HZ;
impl Source {
    fn len(&self) -> u64 {
        match self {
            Source::Still(b) => b.len() as u64,
            Source::Own(b) => b.len() as u64,
            Source::Tone(_) => 44 + TONE,
        }
    }
    fn read(&self, from: u64, to: u64) -> Vec<u8> {
        match self {
            Source::Still(b) => b[from as usize..to as usize].to_vec(),
            Source::Own(b) => b[from as usize..to as usize].to_vec(),
            Source::Tone(who) => {
                let head = wav_head();
                (from..to).map(|i| if i < 44 { head[i as usize] } else { tone(i - 44, *who) }).collect()
            }
        }
    }
}
fn wav_head() -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF");
    h.extend((36 + TONE as u32).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend([1, 0, 1, 0]);
    h.extend((HZ as u32).to_le_bytes());
    h.extend((HZ as u32).to_le_bytes());
    h.extend([1, 0, 8, 0]);
    h.extend(b"data");
    h.extend((TONE as u32).to_le_bytes());
    h
}
/// Leise gezupfte Töne. Die beiden Spuren wechseln einander ab wie zwei, die miteinander reden
fn tone(i: u64, who: u64) -> u8 {
    let step = i / (HZ / 2);
    if (step / 16) % 2 != who || step % 16 > 12 {
        return 128;
    }
    let note = [0, 3, 5, 7, 10, 12][((step * 7 + step / 5 * 3 + who * 2) % 6) as usize];
    let (hz, t) = (if who == 0 { 196.0 } else { 261.6 } * 2f64.powf(f64::from(note) / 12.0), (i % (HZ / 2)) as f64 / HZ as f64);
    let wave = (t * hz * std::f64::consts::TAU).sin() + 0.3 * (t * hz * 2.0 * std::f64::consts::TAU).sin();
    (128.0 + 34.0 * wave * (-7.0 * t).exp() * (t * 200.0).min(1.0)) as u8
}
/// Ein Stück nach dem anderen, wie es über die Leitung käme
pub struct Slices {
    from: Source,
    at: u64,
    end: u64,
}
impl Slices {
    pub fn next(&mut self) -> Option<Vec<u8>> {
        let to = self.end.min(self.at + 64 * 1024);
        (to > self.at).then(|| {
            let d = self.from.read(self.at, to);
            self.at = to;
            d
        })
    }
}
/// „bytes=a-b“, „bytes=a-“, „bytes=-n“; Err = liegt dahinter
fn range(r: &str, size: u64) -> Option<std::result::Result<(u64, u64), ()>> {
    let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
    let (from, to) = match (a.parse::<u64>().ok(), b.parse::<u64>().ok()) {
        (Some(a), b) => (a, b.map_or(size, |b| (b + 1).min(size))),
        (None, Some(n)) => (size.saturating_sub(n), size),
        _ => return None,
    };
    Some(if from < to { Ok((from, to)) } else { Err(()) })
}

/* ---------------------------------------------------------------- Demo */

impl Demo {
    pub fn new(en: bool, scene: &str, events: Arc<dyn Events>) -> Arc<Self> {
        let data = load(en);
        let names = data.peers.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        let stage = Arc::new(Stage {
            en,
            many: scene == "viele",
            world: Mutex::new(World { state: State::default(), peers: Vec::new(), pairing: None, name: if en { "Eva's phone" } else { "Evas Handy" }.into(), names, bin: HashMap::new(), said: HashMap::new(), files: HashMap::new(), ptys: HashMap::new(), codes: HashMap::new(), count: 100 }),
            events,
            data,
            scene: scene.into(),
        });
        {
            let _in = rt().enter();
            let mut w = lock(&stage.world);
            match scene {
                "leer" => {}
                "ziffern" => w.pairing = Some(stage.meet(PairStep::Compare)),
                "warten" => w.pairing = Some(stage.meet(PairStep::WaitForOther)),
                _ => stage.fill(&mut w),
            }
        }
        Arc::new(Demo { stage, life: Mutex::default() })
    }
    fn later(&self, ms: u64, f: impl FnOnce(&Arc<Stage>) + Send + 'static) {
        let stage: Weak<Stage> = Arc::downgrade(&self.stage);
        let task = rt().spawn(async move {
            sleep(Duration::from_millis(ms)).await;
            if let Some(s) = stage.upgrade() {
                f(&s);
            }
        });
        let mut life = lock(&self.life);
        life.retain(|t| !t.0.is_finished());
        life.push(Leash(task));
    }
    /// Der Mensch gegenüber bestätigt auch
    fn agree(&self) {
        self.later(2500, |s| {
            s.edit(|w| {
                if w.pairing.as_ref().is_some_and(|p| p.step == PairStep::WaitForOther) {
                    w.pairing = None;
                    s.fill(w);
                    w.only(|k| k == HOME);
                }
            });
            s.list();
        });
    }
}
impl Stage {
    fn meet(&self, step: PairStep) -> Pairing {
        let known = step != PairStep::Connecting;
        Pairing { step, peer_name: if known { self.data.peers[0].name.clone() } else { String::new() }, code: if known { "318402".into() } else { String::new() }, proxy: self.data.peers[0].proxy.clone() }
    }
    fn fill(self: &Arc<Self>, w: &mut World) {
        let fresh = load(self.en);
        w.state = fresh.state;
        w.peers = fresh.peers.into_iter().map(peer).collect();
        match self.scene.as_str() {
            "ansehen" => {
                for p in &mut w.peers {
                    p.granted = Some(Granted { projects: Shared::Some, level: Level::View, limits: Some(false) });
                }
                edit(&mut w.state.projects, |_| true, |p| p.level = Level::View);
                // Wer nur ansehen darf, erfährt nicht, was drüben jemanden braucht
                edit(&mut w.state.sessions, |s| s.attention.is_some(), |s| s.attention = None);
            }
            "zustaende" => self.troubles(w),
            "viele" => self.multiply(w),
            "limit" => {
                let (at, resets) = (now() - 20 * 60_000, now() + 134 * 60_000);
                for (id, again) in [("demo-12", Some(resets + 3 * 60_000)), ("demo-13", None)] {
                    w.session(&l::with_peer(HOME, id), |s| (s.last_activity, s.limit) = (at, Some(Halt { kind: LimitKind::FiveHour, resets, at, again })));
                }
                for x in Arc::make_mut(&mut w.state.accounts).iter_mut().filter(|a| a.on.iter().any(|id| id.starts_with(HOME))).flat_map(|a| &mut a.limits).filter(|x| x.kind == LimitKind::FiveHour) {
                    x.used = 100.0;
                }
            }
            "alt" => {
                w.peers.iter_mut().for_each(|p| p.can.clear());
                w.state.plans = List::default();
            }
            _ => {}
        }
        if self.scene == "offline" {
            for key in w.peers.iter().map(|p| p.key.clone()).collect::<Vec<_>>() {
                w.away(&key);
            }
        }
        self.open_ptys(w);
        w.sort();
    }
    fn troubles(&self, w: &mut World) {
        let more = |c: &str, name: &str, status, proxy: &str| PeerInfo { id: c.repeat(52), key: c.repeat(10), name: name.into(), color: String::new(), status, since: now() - 40 * 86_400_000, last_seen: now() - 2 * 3_600_000, proxy: proxy.into(), proxy_error: None, proxy_locked: false, said_removed: false, granted: None, can: Vec::new(), version: String::new(), os: Os::Windows, indexing: 1.0 };
        if let Some(office) = w.peers.iter_mut().find(|p| p.key == "b".repeat(10)) {
            office.status = PeerStatus::Connecting;
        }
        let usual = w.peers[0].proxy.clone();
        let mut lena = more("l", self.l("Werkstatt Lena", "Lena's workshop"), PeerStatus::Offline, LOCKED);
        lena.proxy_locked = true;
        lena.proxy_error = refused(None);
        let mut far = more("s", self.l("Almhütte", "Alpine hut"), PeerStatus::Offline, "https://werkbank.example.net");
        far.proxy_error = Some(Msg::with("remote.relayUnreachable", "host", "werkbank.example.net"));
        let mut shop = more("w", self.l("Werkhalle", "Workshop floor"), PeerStatus::Offline, &usual);
        shop.said_removed = true;
        w.peers.extend([lena, far, shop, more("h", self.l("Halle 2", "Workshop 2"), PeerStatus::Versions, &usual), more("t", self.l("Altes Notebook", "Old notebook"), PeerStatus::Removed, &usual)]);
        if let Some(nora) = w.peers.iter_mut().find(|p| p.key == "n".repeat(10)) {
            nora.indexing = 0.4;
        }
        let gone = "b".repeat(10);
        edit(&mut w.state.projects, |p| l::peer_of(&p.id) == gone, |p| p.offline = true);
    }
    /// 60 Projekte, 3000 Sitzungen, 5000 Assets
    fn multiply(&self, w: &mut World) {
        let names: Vec<(&str, &str)> = NAMES.iter().map(|x| x.split_once('|').expect("zwei Sprachen")).collect();
        let root = |n: &str| format!("C:\\Projects\\{}", n.to_lowercase().replace(' ', "-"));
        let peer = w.peers[0].id.clone();
        let projects = Arc::make_mut(&mut w.state.projects);
        for i in projects.len()..60 {
            let (de, en) = names[i % names.len()];
            let name = self.l(de, en).to_string();
            projects.push(Arc::new(Project { id: l::with_peer(HOME, &format!("{}-{i}", root(de).to_lowercase())), root: root(&name), mark: name.chars().filter(|c| c.is_alphabetic()).take(2).collect::<String>().to_uppercase(), name, dirs: Vec::new(), hue: (i * 5 % 12) as u8, pinned: false, hidden: i > 54, last_activity: now() - i as i64 * 31 * 3_600_000, level: Level::Work, peer: peer.clone(), offline: false }));
        }
        let (projects, sessions, assets) = (projects.clone(), w.state.sessions.clone(), w.state.assets.clone());
        let home: Vec<&Arc<Project>> = projects.iter().filter(|p| p.peer == peer).collect();
        let list = Arc::make_mut(&mut w.state.sessions);
        for i in list.len()..3000 {
            let (from, p) = (&sessions[i * 7 % sessions.len()], home[i * i % home.len()]);
            let at = now() - 3_600_000 - i as i64 * 1_700_000;
            list.push(Arc::new(Session { id: l::with_peer(HOME, &format!("viel-{i}")), project_id: p.id.clone(), cwd: p.root.clone(), title: from.title.clone(), icon: "✳".into(), last_prompt: from.last_prompt.clone(), last_activity: at, created_at: at - 3_600_000, pty_id: None, keep: false, live: None, attention: None, limit: None }));
        }
        let list = Arc::make_mut(&mut w.state.assets);
        for i in list.len()..5000 {
            let (from, p) = (&assets[i % assets.len()], home[i % home.len()]);
            let (stem, end) = from.name.rsplit_once('.').unwrap_or((&from.name, ""));
            let name = format!("{stem} {i}.{end}");
            list.push(Arc::new(Asset { id: l::with_peer(HOME, &format!("{}-{i}", l::bare(&from.id))), project_id: p.id.clone(), path: join(&p.root, &name), name, kind: from.kind, by: from.by, at: now() - i as i64 * 900_000, size: from.size, session_id: None }));
        }
        list.sort_by_key(|a| -a.at);
    }
}
/// Diese Antwort im langen Verlauf enthält etwas, das sonst nirgends steht: So lässt sich der Sprung zu einer Fundstelle ansehen
const FAR_BACK: usize = 301;
const NAMES: [&str; 44] = [
    "Obstlager|Fruit Store", "Bootsverleih|Boat Hire", "Kinoplakate|Cinema Posters", "Bienenstand|Apiary", "Turnsaal|Gym Bookings", "Heizraum|Boiler Room", "Kursplaner|Course Planner", "Notenarchiv|Sheet Music", "Radwerkstatt|Bike Workshop", "Fotobox|Photo Booth", "Kräutergarten|Herb Garden",
    "Stimmzettel|Ballot Paper", "Werkzeugausgabe|Tool Hire", "Schneelast|Snow Load", "Gästebuch|Guest Book", "Fundbüro|Lost Property", "Skipass|Ski Pass", "Ersatzteile|Spare Parts", "Parkplatz|Car Park", "Chorprobe|Choir Practice", "Holzliste|Timber List", "Probenplan|Rehearsal Plan",
    "Kühlkette|Cold Chain", "Zeitnehmung|Race Timing", "Speisekarte|Menu Card", "Wasserzähler|Water Meter", "Schlüsselbuch|Key Register", "Baustellenfoto|Site Photos", "Ofenkurve|Kiln Curve", "Saatgut|Seed Stock", "Leihbücherei|Lending Library", "Wegweiser|Signposts",
    "Imkerkasse|Honey Till", "Hallenplan|Hall Plan", "Druckluft|Compressed Air", "Mietvertrag|Lease", "Fahrplan|Timetable", "Pumpwerk|Pump House", "Zaunbau|Fencing", "Glockenturm|Bell Tower", "Sägeplan|Cutting Plan", "Tierarzt|Vet Practice", "Backstube|Bakehouse", "Laufzettel|Routing Slip",
];

/// Antwortet nach kurzer Zeit, wie ein PC am anderen Ende
fn soon<T: Send + 'static>(ms: u64, f: impl FnOnce() -> T + Send + 'static) -> Fut<T> {
    Box::pin(async move {
        sleep(Duration::from_millis(ms)).await;
        f()
    })
}
impl Engine for Demo {
    fn start(&self) {
        self.stage.list();
        if self.stage.scene == "warten" {
            self.agree();
        }
        if self.stage.many {
            // So oft ändert sich etwas, wenn auf mehreren PCs gearbeitet wird
            let stage = Arc::downgrade(&self.stage);
            lock(&self.life).push(Leash(rt().spawn(async move {
                for i in 0usize.. {
                    sleep(Duration::from_millis(300)).await;
                    let Some(s) = stage.upgrade() else { return };
                    s.edit(|w| {
                        let Some(id) = w.state.sessions.get(i * 13 % 40).filter(|s| s.pty_id.is_none() && l::peer_of(&s.id) == HOME).map(|s| s.id.clone()) else { return };
                        w.session(&id, |s| {
                            let status = if s.live.as_ref().is_some_and(|x| x.status == LiveStatus::Busy) { LiveStatus::Idle } else { LiveStatus::Busy };
                            s.live = Some(Live { status, waiting_for: None, place: Place::External, started_at: now() - 600_000, status_at: now(), mem_mb: Some(340.0) });
                            s.last_activity = now();
                        });
                    });
                }
            })));
        }
    }
    fn pause(&self) {}
    fn resume(&self) {}
    fn settled(&self) -> bool {
        true
    }
    fn network_changed(&self) {}
    fn close(&self) {
        lock(&self.life).clear();
        lock(&self.stage.world).ptys.clear();
    }
    fn state(&self) -> Arc<State> {
        // Nur elf Zeiger, die Listen selbst bleiben dieselben
        Arc::new(lock(&self.stage.world).state.clone())
    }
    fn peers(&self) -> Vec<PeerInfo> {
        lock(&self.stage.world).peers.clone()
    }
    fn pairing(&self) -> Option<Pairing> {
        lock(&self.stage.world).pairing.clone()
    }
    fn device(&self) -> DeviceInfo {
        DeviceInfo { id: "z".repeat(52), name: lock(&self.stage.world).name.clone() }
    }
    fn check_link(&self, link: &str) -> Result<LinkInfo> {
        // Hier gilt jeder Link, der wie einer aussieht: Geprüft und benutzt wird er nicht
        match link.split_once("/koppeln#") {
            Some((proxy, secret)) if secret.len() >= 20 => Ok(LinkInfo { proxy: crate::view::host_of(proxy), peer: HOME.into(), has_code: secret.contains('~') }),
            _ => Err(no("remote.errLinkBroken")),
        }
    }
    fn join(&self, link: String) -> Fut<Result<()>> {
        let info = match self.check_link(&link) {
            Ok(i) => i,
            Err(e) => return Box::pin(async { Err(e) }),
        };
        let stage = self.stage.clone();
        if let Some(p) = lock(&stage.world).peers.iter().find(|p| p.key == HOME) {
            let e = Msg::with("remote.errAlready", "name", p.name.as_str()).into();
            return Box::pin(async { Err(e) });
        }
        stage.edit(|w| w.pairing = Some(stage.meet(PairStep::Connecting)));
        Box::pin(async move {
            sleep(Duration::from_millis(900)).await;
            if info.proxy == crate::view::host_of(LOCKED) && !info.has_code {
                let why = stage.edit(|w| {
                    let why = refused(w.codes.get(&info.proxy));
                    if why.is_some() {
                        w.pairing = None;
                    }
                    why
                });
                if let Some(m) = why {
                    return Err(m.into());
                }
            }
            if stage.edit(|w| if w.pairing.is_some() { w.pairing = Some(stage.meet(PairStep::Compare)); true } else { false }) { Ok(()) } else { Err(no("remote.errPairCancelled")) }
        })
    }
    fn confirm(&self, same: bool) {
        let asked = self.stage.edit(|w| {
            let asked = w.pairing.as_ref().is_some_and(|p| p.step == PairStep::Compare);
            if asked {
                w.pairing = same.then(|| self.stage.meet(PairStep::WaitForOther));
            }
            asked
        });
        if asked && same {
            self.agree();
        } else if asked {
            self.stage.events.message(MessageKind::Error, Msg::new("remote.errPairDiffers"));
        }
    }
    fn cancel_pairing(&self) {
        self.stage.edit(|w| w.pairing = None);
    }
    fn update_peer(&self, id: &str, name: Option<&str>, color: Option<&str>) {
        self.stage.edit(|w| {
            let own = w.names.get(id).cloned();
            for p in w.peers.iter_mut().filter(|p| p.id == id) {
                match name.map(str::trim) {
                    Some("") => p.name = own.clone().unwrap_or_else(|| p.name.clone()),
                    Some(n) => p.name = n.into(),
                    None => {}
                }
                if let Some(c) = color {
                    p.color = c.into();
                }
            }
        });
    }
    fn remove_peer(&self, id: &str) {
        self.stage.edit(|w| w.only(|k| !id.starts_with(k)));
    }
    fn set_device_name(&self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(no("remote.errNameEmpty"));
        }
        self.stage.edit(|w| w.name = name.into());
        Ok(())
    }
    fn set_proxy_code(&self, proxy: &str, code: &str) -> Result<()> {
        if !code.is_empty() && !l::is_access_code(code) {
            return Err(no("remote.errProxyCode"));
        }
        let host = crate::view::host_of(proxy);
        self.stage.edit(|w| {
            if code.is_empty() {
                w.codes.remove(&host);
            } else {
                w.codes.insert(host.clone(), code.into());
            }
        });
        if host != crate::view::host_of(LOCKED) {
            return Ok(());
        }
        self.stage.edit(|w| {
            for p in w.peers.iter_mut().filter(|p| p.proxy == LOCKED) {
                p.status = if code.is_empty() { PeerStatus::Offline } else { PeerStatus::Connecting };
                p.proxy_locked = code.is_empty();
                p.proxy_error = refused(None).filter(|_| code.is_empty());
            }
        });
        if !code.is_empty() {
            self.later(1200, move |s| {
                s.edit(|w| {
                    let why = refused(w.codes.get(&host));
                    for p in w.peers.iter_mut().filter(|p| p.proxy == LOCKED) {
                        p.proxy_locked = why.is_some();
                        p.proxy_error = why.clone();
                        if why.is_some() {
                            p.status = PeerStatus::Offline;
                        } else {
                            (p.status, p.last_seen) = (PeerStatus::Connected, now());
                            p.granted = Some(Granted { projects: Shared::None, level: Level::View, limits: Some(false) });
                        }
                    }
                });
            });
        }
        Ok(())
    }
    fn call(&self, method: &'static str, args: Value) -> Fut<Result<Value>> {
        let stage = self.stage.clone();
        soon(if matches!(method, "terms" | "seen") { 5 } else { 160 }, move || {
            let out = stage.call(method, &args);
            stage.events.changed();
            if matches!(method, "openShell" | "openSession" | "newSession")
                && let Some(t) = out.as_ref().ok().and_then(|v| v["ptyId"].as_str()).and_then(|id| lock(&stage.world).ptys.get(id).map(|p| p.info.clone()))
            {
                stage.events.term(t);
            }
            if method == "closeTerm" || method == "park" {
                // Die Liste der offenen Terminals steht nicht im Stand
                for id in strings(&args[0]).into_iter().chain(args[0].as_str().map(String::from)) {
                    stage.events.exit(TermExit { pty_id: id, session_id: String::new(), code: 0, early: false });
                }
            }
            out
        })
    }
    fn write(&self, pty: &str, data: &str) -> Fut<bool> {
        let w = lock(&self.stage.world);
        if let Err(f) = w.may(pty, true) {
            drop(w);
            // Wie in der Leitung: Die Meldung kommt nach der Absage, nicht mitten im Aufruf
            let (stage, lost) = (self.stage.clone(), leitung::Unsent { pty_id: pty.into(), text: data.into(), chars: data.chars().count() as u64, why: f.msg });
            tokio::spawn(async move { stage.events.unsent(lost) });
            return Box::pin(async { false });
        }
        if let Some(p) = w.ptys.get(pty) {
            let _ = p.to.send(To::Write(data.into()));
        }
        Box::pin(async { true })
    }
    fn submit(&self, pty: &str, text: &str) -> Fut<Result<Submitted>> {
        let w = lock(&self.stage.world);
        if let Err(f) = w.may(pty, true) {
            return Box::pin(async { Err(f) });
        }
        let (tell, told) = tokio::sync::oneshot::channel();
        if let Some(p) = w.ptys.get(pty) {
            let _ = p.to.send(To::Submit(text.into(), tell));
        }
        Box::pin(async { told.await.unwrap_or_else(|_| Err(no("remote.errFailed"))) })
    }
    /// Dauert spürbar: So lässt sich an der Demo prüfen, dass inzwischen keine zweite hinausgeht
    fn answer(&self, pty: &str, data: &str, _seen: &str) -> Fut<Result<Instant>> {
        let (stage, pty, data) = (self.stage.clone(), pty.to_owned(), data.to_owned());
        Box::pin(async move {
            lock(&stage.world).may(&pty, true)?;
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let w = lock(&stage.world);
            w.may(&pty, true)?;
            let (p, at) = (w.ptys.get(&pty).ok_or_else(|| no("remote.errRefused"))?, Instant::now());
            let _ = p.to.send(To::Write(data));
            Ok(at)
        })
    }
    fn echo(&self, _pty: &str) -> Fut<Result<()>> {
        Box::pin(async { Ok(()) })
    }
    fn resize(&self, pty: &str, cols: u16, rows: u16) {
        if let Some(p) = lock(&self.stage.world).ptys.get(pty) {
            let _ = p.to.send(To::Size(cols, rows));
        }
    }
    fn viewing(&self, _ptys: &[String], session: &str) {
        // Wer nur ansehen darf, nimmt drüben nichts weg
        let hit = {
            let w = lock(&self.stage.world);
            !session.is_empty() && w.may(session, true).is_ok() && w.state.sessions.iter().any(|s| s.id == session && s.attention.as_ref().is_some_and(|a| a.reason == Reason::Done))
        };
        if hit {
            self.stage.edit(|w| w.session(session, |s| s.attention = None));
        }
    }
    fn attach(&self, pty: &str, sink: Arc<dyn TermSink>, _resume: bool) -> Hold {
        let w = lock(&self.stage.world);
        // Ohne Leitung weiß es niemand, dann schweigt auch die echte
        let known = w.peers.iter().any(|p| p.key == l::peer_of(pty) && p.status == PeerStatus::Connected);
        Hold::Demo(match w.ptys.get(pty) {
            Some(p) => p.attach(sink),
            None => terms::nobody(known.then_some(sink)),
        })
    }
    fn file(&self, kind: FileKind, id: String, rel: Option<String>, r: Option<String>) -> Fut<Result<Body>> {
        let stage = self.stage.clone();
        soon(if kind == FileKind::Thumb { 60 } else { 200 }, move || {
            let (from, mime) = stage.bytes(kind, &id, rel.as_deref())?;
            let size = from.len();
            let (status, at, end) = match r.as_deref().and_then(|r| range(r, size)) {
                None => (200, 0, size),
                Some(Ok((a, b))) => (206, a, b),
                Some(Err(())) => (416, 0, 0),
            };
            let told = match status {
                206 => Some(format!("bytes {at}-{}/{size}", end - 1)),
                416 => Some(format!("bytes */{size}")),
                _ => None,
            };
            Ok(Body { status, mime: mime.into(), length: end - at, range: told, from: Origin::Demo(Slices { from, at, end }) })
        })
    }
    fn upload(&self, project: String, name: String, file: PathBuf, size: u64, mut sent: Sent) -> Fut<Result<String>> {
        let stage = self.stage.clone();
        Box::pin(async move {
            lock(&stage.world).may(&project, true)?;
            for i in 1..=12 {
                sleep(Duration::from_millis(110)).await;
                sent(size * i / 12);
            }
            // Große Dateien gibt es danach nur dem Namen nach: Im Speicher hat ein Film nichts verloren
            let bytes = if size <= 20_000_000 { tokio::fs::read(&file).await.map_err(|_| no("app.errFileGone"))? } else { Vec::new() };
            stage.edit(|w| {
                let p = w.state.projects.iter().find(|p| p.id == project).cloned().ok_or_else(|| no("remote.errRefused"))?;
                let (id, path) = (w.next(&project, "o"), join(&join(&p.root, stage.l("vom-handy", "from-phone")), &name));
                let kind = match name.rsplit('.').next().unwrap_or_default().to_lowercase().as_str() {
                    "jpg" | "jpeg" | "png" | "gif" | "webp" => AssetKind::Image,
                    "pdf" => AssetKind::Pdf,
                    "md" => AssetKind::Markdown,
                    "csv" | "tsv" => AssetKind::Table,
                    "txt" | "json" | "log" => AssetKind::Text,
                    "mp4" | "mov" => AssetKind::Video,
                    "mp3" | "m4a" | "wav" => AssetKind::Audio,
                    "docx" | "xlsx" | "pptx" => AssetKind::Office,
                    _ => AssetKind::Other,
                };
                w.files.insert(id.clone(), Arc::new(bytes));
                push(&mut w.state.assets, Asset { id, project_id: project, name, path: path.clone(), kind, by: By::You, at: now(), size: size as i64, session_id: None });
                Ok(path)
            })
        })
    }
    fn tcp(&self, project: String, port: u16) -> Fut<Result<Box<dyn Pipe>>> {
        let stage = self.stage.clone();
        Box::pin(async move {
            let title = {
                let w = lock(&stage.world);
                w.may(&project, true)?;
                w.state.apps.iter().find(|a| a.port == port).map(|a| a.title.clone()).ok_or_else(|| no("remote.errAppGone"))?
            };
            let (near, mut far) = tokio::io::duplex(64 * 1024);
            tokio::spawn(async move {
                let (mut buf, mut n) = (vec![0; 64 * 1024], 0);
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") && n < buf.len() {
                    match far.read(&mut buf[n..]).await {
                        Ok(k) if k > 0 => n += k,
                        _ => return,
                    }
                }
                let (lead, rows, ok) = if port == 4321 {
                    (stage.l("Musterfronten für die Küche. Tippe an, was dir gefällt.", "Sample fronts for the kitchen. Tap the ones you like."), json!([stage.l("Eiche, geölt", "Oak, oiled"), stage.l("Nuss, matt", "Walnut, matt"), stage.l("Zirbe, natur", "Swiss pine, natural")]), stage.l("Merken", "Keep"))
                } else {
                    (stage.l("Offene Meldungen, je Stütze nur die letzte.", "Open alarms, only the latest one per tower."), json!([stage.l("Stütze 4: Seillage", "Tower 4: rope position"), stage.l("Stütze 7: Wind über Grenzwert", "Tower 7: wind above limit"), stage.l("Bergstation: Türkontakt", "Top station: door contact")]), stage.l("Quittieren", "Acknowledge"))
                };
                let page = SITE.replace("{title}", &title).replace("{lead}", lead).replace("{rows}", &rows.to_string()).replace("{ok}", &json!(ok).to_string());
                let _ = far.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len()).as_bytes()).await;
                let _ = far.shutdown().await;
            });
            Ok(Box::new(near) as Box<dyn Pipe>)
        })
    }
}
impl World {
    pub fn close(&mut self, pty: &str) -> Option<Pty> {
        self.ptys.remove(pty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Quiet;
    impl Events for Quiet {
        fn changed(&self) {}
        fn message(&self, _: MessageKind, _: Msg) {}
    }
    /// Die Beispieldaten stehen auf den Bildern im Store. Was in beiden Sprachen gleich lautet, ist nur dort richtig, wo es keine Sprache hat
    #[test]
    fn englisch_ohne_deutsche_reste() {
        fn walk(de: &Value, en: &Value, key: &str, same: &mut Vec<String>) {
            match (de, en) {
                (Value::Object(a), Value::Object(b)) => b.iter().for_each(|(k, v)| walk(a.get(k).unwrap_or(&Value::Null), v, k, same)),
                (Value::Array(a), Value::Array(b)) => b.iter().enumerate().for_each(|(i, v)| walk(a.get(i).unwrap_or(&Value::Null), v, key, same)),
                // Kennungen und Wörter des Protokolls bekommt niemand zu sehen
                (Value::String(a), Value::String(b)) if a == b && !b.starts_with('@') && !matches!(key, "peer" | "on" | "plan" | "level" | "projects" | "status" | "where" | "reason" | "kind" | "by" | "waitingFor" | "file" | "transcript" | "color" | "icon" | "system" | "proxy" | "id" | "key" | "time" | "repeat" | "result" | "k" | "can" | "type" | "model" | "state") => same.push(b.clone()),
                _ => {}
            }
        }
        let mut same = Vec::new();
        walk(&serde_json::from_str(DE).unwrap(), &serde_json::from_str(EN).unwrap(), "", &mut same);
        same.retain(|s| s.len() > 2 && !s.starts_with("http://localhost:") && !s.starts_with("+43"));
        same.sort_unstable();
        same.dedup();
        assert_eq!(same, ["claude", "dev", "node.exe", "npm run dev"]);
    }
    /// Subagents und Dateien stehen an ihrer Antwort, der arbeitende am Ende, und jeder lässt sich aufklappen
    #[test]
    fn subagents_im_verlauf() {
        use crate::{AgentStatus, Author};
        let (c, id) = (client("de", ""), "@eeeeeeeeee~demo-1".to_string());
        let h = rt().block_on(c.history(id.clone(), None)).unwrap();
        let last = h.turns.last().unwrap();
        assert_eq!(last.agents.iter().map(|a| (a.title.as_str(), a.status, a.model.as_str())).collect::<Vec<_>>(), [("Meldungen vom 14. auswerten", AgentStatus::Done, "Sonnet 5.6"), ("Tests für die Gruppierung", AgentStatus::Stopped, "Opus 5.6")]);
        assert!(last.agents.iter().all(|a| a.at < a.until && a.until < last.at), "sie liefen vor der Antwort");
        assert_eq!(last.assets.len(), 3);
        assert!(last.assets.iter().all(|x| c.asset(x.clone()).is_some()), "die Dateien gibt es");
        let now = h.now.expect("sie arbeitet gerade");
        assert_eq!((now.agents.len(), now.agents[0].status), (1, AgentStatus::Running));
        for a in last.agents.iter().chain(&now.agents) {
            let t = rt().block_on(c.agent_history(id.clone(), a.id.clone(), None)).unwrap();
            assert_eq!((t.turns[0].by, t.turns.len(), t.before), (Author::You, 2, 0), "{}", a.title);
            assert!(t.turns[0].at <= t.turns[1].at && (t.turns[0].at - a.at).abs() < 5000, "Zeiten von {}", a.title);
        }
        // Einer, den ein Subagent selbst gestartet hat, und einer, den es nicht gibt
        let inner = rt().block_on(c.agent_history(id.clone(), last.agents[0].id.clone(), None)).unwrap().turns[1].agents[0].id.clone();
        assert_eq!(rt().block_on(c.agent_history(id.clone(), inner, None)).unwrap().turns.len(), 2);
        assert!(rt().block_on(c.agent_history(id, "gibt-es-nicht".into(), None)).unwrap().turns.is_empty());
    }
    fn client(lang: &str, scene: &str) -> Arc<crate::Client> {
        crate::Client::demo(lang.into(), scene.into(), std::env::temp_dir().join(format!("wb-demo-{}", crate::random_hex(6))).to_string_lossy().into_owned(), Arc::new(Lost::default()))
    }
    fn key<T>(r: std::result::Result<T, crate::Fail>) -> String {
        r.err().map(|crate::Fail::Failed { phrase }| phrase.key).unwrap_or_default()
    }
    #[test]
    fn zeitplaene() {
        use crate::{PlanInput, Repeat, RunResult};
        let c = client("de", "");
        let of = |root: &str| c.projects().into_iter().find(|p| p.root.ends_with(root)).unwrap().id;
        let cable = of("seilbahn-leitstand");
        let p = c.plans(cable.clone()).remove(0);
        assert_eq!((&*p.title, &*p.time, p.repeat, p.on, c.counts(cable.clone()).plans), ("Störmeldungen der Nacht", "06:30", Repeat::Workdays, true, 1));
        assert!(p.next.is_some_and(|t| t > now()) && p.runs[0].at < now() && p.runs[0].at > p.runs[1].at && (p.next.unwrap() - p.runs[0].at) % 60_000 == 0, "{p:?}");
        assert_eq!((p.runs[0].result, p.runs[1].why.as_ref().map(|w| &*w.key)), (RunResult::Started, Some("plan.stillRunning")));
        assert!(c.session(p.runs[0].session_id.clone().unwrap()).is_some());
        // Neu, ändern, ausschalten, löschen, zurückholen
        let input = PlanInput { id: None, project_id: cable.clone(), title: " ".into(), prompt: "Wetter ansehen\nund melden".into(), time: "00:00".into(), repeat: Repeat::Weekly, days: vec![7, 1, 7], date: String::new(), on: true };
        let id = rt().block_on(c.save_plan(input.clone())).unwrap();
        let p = c.plan(id.clone()).unwrap();
        assert_eq!((&*p.title, &p.days[..], p.next.is_some(), p.runs.len()), ("Wetter ansehen", &[1, 7][..], true, 0));
        let once = PlanInput { id: Some(id.clone()), title: "Einmal".into(), repeat: Repeat::Once, date: "2020-02-29".into(), ..input.clone() };
        assert_eq!(c.plan_problem(once.clone()), None);
        assert_eq!(key(rt().block_on(c.save_plan(once.clone()))), "plan.past");
        assert_eq!(rt().block_on(c.save_plan(PlanInput { on: false, ..once })).unwrap(), id);
        assert_eq!((c.plans(cable.clone()).len(), c.plans(cable.clone())[1].next), (2, None), "Ausgeschaltetes steht hinten");
        assert_eq!(key(rt().block_on(c.set_plan(id.clone(), true))), "plan.past");
        rt().block_on(c.remove_plan(id.clone())).unwrap();
        assert_eq!((c.plan(id.clone()), key(rt().block_on(c.set_plan(id.clone(), true)))), (None, "plan.gone".into()));
        rt().block_on(c.undo(id.clone())).unwrap();
        assert_eq!(c.plan(id).unwrap().title, "Einmal");
        assert_eq!(key(rt().block_on(c.save_plan(PlanInput { prompt: " ".into(), ..input.clone() }))), "plan.noPrompt");
        // Nur ansehen, nicht erreichbar, zu alt
        let film = c.projects().into_iter().find(|p| p.level == crate::Level::View && !p.offline).unwrap().id;
        assert!(c.rights(cable).plan && !c.rights(film.clone()).plan);
        assert_eq!(key(rt().block_on(c.save_plan(PlanInput { project_id: film, ..input.clone() }))), "remote.errRight");
        let old = client("en", "alt");
        let (r, project) = (old.rights(input.project_id.clone()), old.projects().into_iter().find(|p| p.level == crate::Level::Work).unwrap().id);
        assert_eq!((r.work, r.plan, old.plans(project.clone()).len()), (true, false, 0));
        assert_eq!(key(rt().block_on(old.save_plan(PlanInput { project_id: project, ..input }))), "plan.needsUpdate");
        assert!(rt().block_on(old.search_answers("tower".into())).unwrap().is_empty());
        let off = client("de", "offline");
        assert!(off.projects().iter().any(|p| !off.plans(p.id.clone()).is_empty() && !off.rights(p.id.clone()).plan));
    }
    #[test]
    fn am_limit() {
        use crate::SessionState::{AtLimit, GoesOn};
        let c = client("en", "limit");
        let all = || c.sessions().into_iter().filter(|s| s.limit.is_some()).map(|s| (s.id, s.state, s.limit.unwrap())).collect::<Vec<_>>();
        let was = all();
        assert_eq!(was.iter().map(|x| x.1).collect::<Vec<_>>(), [GoesOn, AtLimit]);
        assert_eq!((c.accounts()[0].used, was[1].2.again), (100.0, None));
        rt().block_on(c.set_go_on(was[1].0.clone(), true)).unwrap();
        rt().block_on(c.set_go_on(was[0].0.clone(), false)).unwrap();
        assert_eq!(all().iter().map(|x| x.1).collect::<Vec<_>>(), [AtLimit, GoesOn]);
        assert!(all()[1].2.again.unwrap() > was[1].2.resets);
        let other = c.sessions().into_iter().find(|s| s.limit.is_none() && c.rights(s.id.clone()).plan).unwrap().id;
        assert_eq!(key(rt().block_on(c.set_go_on(other, true))), "plan.notStopped");
    }
    #[test]
    fn suche_in_antworten() {
        for (lang, q, loose) in [("de", "neuen Blitzableiter", "stutze liegt blitz"), ("en", "new lightning rod", "tower report lightning")] {
            let c = client(lang, "viele");
            let find = |q: &str| rt().block_on(c.search_answers(q.into())).unwrap();
            let hits = find(q);
            let hit = &hits[0];
            assert!(hits.len() == 1 && hit.exact && !hit.text.contains('*') && hit.text.starts_with('…') && hit.text.contains(q), "{hits:?}");
            assert_eq!(find(loose).iter().map(|h| (h.at, h.exact)).collect::<Vec<_>>(), [(hit.at, false)]);
            // Weit hinten: Die letzten Nachrichten enthalten die Stelle nicht, der Sprung schon
            let page = |before| rt().block_on(c.history(hit.session_id.clone(), before)).unwrap();
            let here = |h: &crate::History| h.turns.iter().position(|t| t.at == hit.at && t.by == crate::Author::Claude && t.text.contains("**"));
            assert_eq!(here(&page(None)), None);
            let h = page(Some(hit.before));
            assert_eq!(here(&h), Some(h.turns.len() - 1));
            // Was überall steht, kommt nach Zeit, höchstens dreimal je Sitzung und achtzigmal insgesamt
            let many = find(if lang == "de" { "stütze" } else { "tower" });
            assert!(many.len() == 80 && many.is_sorted_by(|a, b| a.at >= b.at));
            assert!(many.iter().all(|h| many.iter().filter(|x| x.session_id == h.session_id).count() <= 3 && c.rights(h.session_id.clone()).work));
            assert!(find("x").is_empty() && find("gibtesnirgends").is_empty());
        }
    }
    /// Auf einem schmalen Handy ragt keine Zeile über den Rand: Sonst bräche der Bildschirm der App sie mitten im Wort um
    #[test]
    fn terminals_passen_auf_ein_schmales_handy() {
        #[derive(Default)]
        struct Page(Mutex<String>);
        impl crate::TermSink for Page {
            fn reset(&self) {}
            fn resumed(&self) {}
            fn caught_up(&self) {}
            fn data(&self, b: Vec<u8>) {
                self.0.lock().unwrap().push_str(&String::from_utf8(b).unwrap());
            }
            fn size(&self, _: u16, _: u16, _: bool, _: String) {}
            fn ended(&self, _: i32) {}
            fn away(&self) {}
        }
        for lang in ["de", "en"] {
            let c = crate::Client::demo(lang.into(), String::new(), std::env::temp_dir().join(format!("wb-demo-{}", crate::random_hex(6))).to_string_lossy().into_owned(), Arc::new(Lost::default()));
            let all: Vec<_> = c.sessions().into_iter().filter(|s| c.rights(s.id.clone()).work).filter_map(|s| s.pty_id).collect();
            assert!(all.len() > 3);
            for pty in all {
                let page = Arc::new(Page::default());
                let term = c.attach(pty.clone(), page.clone(), false);
                term.resize(40, 30);
                term.take_size();
                std::thread::sleep(Duration::from_millis(400));
                let text = page.0.lock().unwrap().rsplit("\x1b[2J").next().unwrap().split("\x1b[J").next().unwrap().to_string();
                let mut code = false;
                let plain: String = text.chars().filter(|c| match c { '\x1b' => { code = true; false } c if code => { code = !c.is_ascii_alphabetic(); false } _ => true }).collect();
                assert!(plain.lines().count() > 5 && plain.lines().all(|l| l.trim_end_matches('\r').chars().count() <= 40), "{lang} {pty}\n{plain}");
                assert!(lang == "de" || !["bericht", "probe", "versand", "schicht", "vorschau", "rolle"].iter().any(|w| plain.to_lowercase().contains(w)), "{plain}");
            }
        }
    }
    #[test]
    fn every_scene_holds_together() {
        for en in [false, true] {
            for scene in ["", "voll", "leer", "ziffern", "warten", "offline", "ansehen", "zustaende", "viele", "limit", "alt"] {
                let d = Demo::new(en, scene, Arc::new(Quiet));
                let (s, peers) = (d.state(), d.peers());
                assert_eq!(s.projects.is_empty(), matches!(scene, "leer" | "ziffern" | "warten"), "{scene}");
                assert!(s.sessions.iter().all(|x| s.projects.iter().any(|p| p.id == x.project_id)), "{scene}");
                assert!(s.projects.iter().all(|x| peers.iter().any(|p| p.id == x.peer && p.key == l::peer_of(&x.id))), "{scene}");
                assert!(s.sessions.is_sorted_by_key(|x| -x.last_activity) && s.projects.is_sorted_by_key(|x| -x.last_activity) && s.assets.is_sorted_by_key(|x| -x.at), "{scene}");
                let mut ids: Vec<&str> = s.sessions.iter().map(|x| x.id.as_str()).chain(s.assets.iter().map(|x| x.id.as_str())).collect();
                ids.sort_unstable();
                assert!(ids.windows(2).all(|w| w[0] != w[1]), "{scene}: doppelte Kennung");
                // Jede Datei lässt sich holen
                if scene == "voll" {
                    for a in s.assets.iter().filter(|a| peers.iter().any(|p| p.key == l::peer_of(&a.id) && p.status == PeerStatus::Connected)) {
                        assert!(d.stage.bytes(FileKind::Asset, &a.id, None).unwrap().0.len() > 100, "{}", a.name);
                    }
                }
            }
        }
    }
    /// Reihenfolge der Rufe wie an der echten Leitung, und der PC unter Linux verhält sich auch so
    #[test]
    fn terminals_like_the_real_ones() {
        #[derive(Default)]
        struct Notes(Mutex<String>);
        impl Notes {
            fn add(&self, s: &str) {
                self.0.lock().unwrap().push_str(s);
            }
        }
        impl crate::TermSink for Notes {
            fn reset(&self) {
                self.add("<reset>");
            }
            fn resumed(&self) {
                self.add("<resumed>");
            }
            fn caught_up(&self) {
                self.add("<da>");
            }
            fn data(&self, b: Vec<u8>) {
                self.add(&String::from_utf8(b).unwrap());
            }
            fn size(&self, _: u16, _: u16, _: bool, _: String) {}
            fn ended(&self, _: i32) {}
            fn away(&self) {}
        }
        struct Deaf;
        impl crate::Watcher for Deaf {
            fn changed(&self, _: Vec<crate::Part>) {}
            fn message(&self, _: crate::MessageKind, _: crate::Phrase) {}
            fn unsent(&self, _: Arc<crate::Unsent>) {}
        }
        let c = crate::Client::demo("de".into(), String::new(), std::env::temp_dir().join(format!("wb-demo-{}", crate::random_hex(6))).to_string_lossy().into_owned(), Arc::new(Deaf));
        let (home, office) = (c.projects().into_iter().find(|p| p.root.starts_with("C:\\")).unwrap(), c.projects().into_iter().find(|p| p.root == "/srv/fuhrpark").unwrap());
        assert_eq!((c.os_of(home.id.clone()), c.os_of(office.id.clone()), c.os_of("@zzzzzzzzzz~x".into())), (crate::Os::Windows, crate::Os::Linux, crate::Os::Windows));
        for (project, name, prompt, there) in [(&home, "PowerShell", "PS C:\\", "\\server"), (&office, "bash", ":\x1b[38;2;150;170;245m/srv/fuhrpark", "/srv/fuhrpark/server")] {
            let pty = rt().block_on(c.open_shell(project.id.clone(), String::new(), Some("cd server".into()), 80, 24)).unwrap();
            let seen = Arc::new(Notes::default());
            let term = c.attach(pty.clone(), seen.clone(), false);
            std::thread::sleep(Duration::from_millis(600));
            let info = c.terms(project.id.clone()).into_iter().find(|t| t.id == pty).unwrap();
            assert_eq!((info.name.as_str(), info.os), (name, c.os_of(pty)));
            let text = seen.0.lock().unwrap().clone();
            assert!(text.starts_with("<reset>") && text.ends_with("<da>") && text.matches("<da>").count() == 1, "{text:?}");
            assert!(text.contains(prompt) && text.contains(there), "{text:?}");
            term.detach();
        }
    }
    /// Bei offener Freigabe lehnt die Demo ab wie der PC, und mit „Erlaubnis sofort“ geht sie genau beim Abschicken auf
    #[test]
    fn auftrag_bestaetigt_keine_freigabe() {
        let ears = Arc::new(Lost::default());
        let c = crate::Client::demo("de".into(), String::new(), std::env::temp_dir().join(format!("wb-demo-{}", crate::random_hex(6))).to_string_lossy().into_owned(), ears.clone());
        let ask = c.board(None, 10).needs.into_iter().find(|s| s.state == crate::SessionState::WaitingPermission && s.pty_id.is_some()).unwrap();
        let pty = ask.pty_id.unwrap();
        let term = c.attach(pty.clone(), Arc::new(Dark), false);
        let until = |what: &str, f: &dyn Fn() -> bool| {
            for _ in 0..100 {
                if f() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("nicht eingetreten: {what}");
        };
        let state = || c.session(ask.id.clone()).unwrap().state;
        let refused = |n: usize, text: &str| {
            until("Absage", &|| ears.0.lock().unwrap().len() == n);
            let u = ears.0.lock().unwrap()[n - 1].clone();
            assert_eq!((u.id(), u.why().key.as_str(), u.text().as_str(), u.maybe_arrived(), u.can_send_again()), (pty.clone(), "remote.errAsks", text, false, true));
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(state(), crate::SessionState::WaitingPermission, "das Enter hat bestätigt");
            u
        };
        term.send_prompt("Weiter so".into());
        refused(1, "Weiter so\n");
        term.send_prompt(String::new());
        refused(2, "\n");
        term.write(b"3".to_vec());
        until("abgelehnt", &|| state() == crate::SessionState::Ready);
        term.send_prompt("Erlaubnis sofort, bitte".into());
        let u = refused(3, "Erlaubnis sofort, bitte\n");
        term.write(b"3".to_vec());
        until("wieder abgelehnt", &|| state() == crate::SessionState::Ready);
        u.send_again();
        until("jetzt angekommen", &|| c.session(ask.id.clone()).unwrap().last_prompt == "Erlaubnis sofort, bitte");
        assert_eq!(ears.0.lock().unwrap().len(), 3);
        term.detach();
    }
    /// „Zwei Erlaubnisse“: Auf das erste Ja folgt sofort die nächste Frage, und in der Liste ändert sich dazwischen nichts. Die Antwort kehrt erst zurück, wenn sie zu sehen ist
    #[test]
    fn zwei_fragen_hintereinander() {
        #[derive(Default)]
        struct Text(Mutex<String>);
        impl crate::TermSink for Text {
            fn reset(&self) {}
            fn resumed(&self) {}
            fn caught_up(&self) {}
            fn data(&self, b: Vec<u8>) {
                self.0.lock().unwrap().push_str(&String::from_utf8(b).unwrap());
            }
            fn size(&self, _: u16, _: u16, _: bool, _: String) {}
            fn ended(&self, _: i32) {}
            fn away(&self) {}
        }
        for (lang, prompt, one, two) in [("de", "Zwei Erlaubnisse, bitte", "npm run bericht -- --probe", "npm run versand"), ("en", "Two permissions, please", "npm run report -- --sample", "npm run send")] {
            let c = crate::Client::demo(lang.into(), String::new(), std::env::temp_dir().join(format!("wb-demo-{}", crate::random_hex(6))).to_string_lossy().into_owned(), Arc::new(Lost::default()));
            let ask = c.board(None, 10).needs.into_iter().find(|s| s.state == crate::SessionState::WaitingPermission && s.pty_id.is_some()).unwrap();
            let page = Arc::new(Text::default());
            let term = c.attach(ask.pty_id.unwrap(), page.clone(), false);
            let state = || c.session(ask.id.clone()).unwrap().state;
            let has = |s: &str| page.0.lock().unwrap().contains(s);
            let until = |what: &str, f: &dyn Fn() -> bool| {
                for _ in 0..100 {
                    if f() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                panic!("nicht eingetreten: {what}");
            };
            until("erste Frage", &|| has(one));
            term.write(b"3".to_vec());
            until("abgelehnt", &|| state() == crate::SessionState::Ready);
            term.send_prompt(prompt.into());
            until("fragt", &|| state() == crate::SessionState::WaitingPermission);
            assert!(!has(two));
            let at = Instant::now();
            let ok = rt().block_on(async {
                let first = term.answer(b"1".to_vec());
                tokio::pin!(first);
                // Solange sie läuft, geht keine zweite hinaus
                tokio::select! { biased; _ = &mut first => panic!("zu früh"), () = sleep(Duration::from_millis(200)) => {} }
                assert!(!term.answer(b"1".to_vec()).await);
                first.await
            });
            assert!(ok && has(two) && at.elapsed() > Duration::from_millis(1700), "{:?}", at.elapsed());
            assert_eq!(state(), crate::SessionState::WaitingPermission, "die zweite steht noch offen");
            assert!(rt().block_on(term.answer(b"1".to_vec())));
            until("arbeitet weiter", &|| state() != crate::SessionState::WaitingPermission);
            term.detach();
        }
    }
    struct Dark;
    impl crate::TermSink for Dark {
        fn reset(&self) {}
        fn resumed(&self) {}
        fn caught_up(&self) {}
        fn data(&self, _: Vec<u8>) {}
        fn size(&self, _: u16, _: u16, _: bool, _: String) {}
        fn ended(&self, _: i32) {}
        fn away(&self) {}
    }
    #[derive(Default)]
    struct Lost(std::sync::Mutex<Vec<Arc<crate::Unsent>>>);
    impl crate::Watcher for Lost {
        fn changed(&self, _: Vec<crate::Part>) {}
        fn message(&self, _: crate::MessageKind, _: crate::Phrase) {}
        fn unsent(&self, lost: Arc<crate::Unsent>) {
            self.0.lock().unwrap().push(lost);
        }
    }
    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-9", 100), Some(Ok((0, 10))));
        assert_eq!(range("bytes=90-", 100), Some(Ok((90, 100))));
        assert_eq!(range("bytes=-5", 100), Some(Ok((95, 100))));
        assert_eq!(range("bytes=100-", 100), Some(Err(())));
        assert_eq!(range("zeilen=1-2", 100), None);
    }
}
