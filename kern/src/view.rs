//! Macht aus dem Stand der Leitung, was die App sieht: Aufzählungen statt Wörter, fertige Listen, die Tafel, das Sprungfeld.
//! Kopiert wird erst beim Fragen und nur, was gefragt ist: Eine Tafel mit 200 Zeilen kostet nichts, auch wenn 3000 Sitzungen dahinter liegen.
use crate::{fuzzy::Query, rt::now, say::*, types::*};
use leitung::{self as l, State};
use std::collections::{HashMap, HashSet};

fn far(id: &Option<String>) -> Option<String> {
    id.clone().filter(|x| !x.is_empty())
}
pub fn level(x: l::Level) -> Level {
    match x {
        l::Level::View => Level::View,
        l::Level::Work => Level::Work,
    }
}
fn author(x: l::By) -> Author {
    match x {
        l::By::Claude => Author::Claude,
        l::By::You => Author::You,
    }
}
impl From<&l::Project> for Project {
    fn from(p: &l::Project) -> Self {
        Project {
            id: p.id.clone(),
            peer: p.peer.clone(),
            name: p.name.clone(),
            root: p.root.clone(),
            dirs: p.dirs.clone(),
            hue: p.hue,
            mark: p.mark.clone(),
            pinned: p.pinned,
            hidden: p.hidden,
            last_activity: p.last_activity,
            offline: p.offline,
            level: level(p.level),
        }
    }
}
/// Gleiche Reihenfolge wie statusText in werkbank/src/renderer/format.ts
fn state_of(s: &l::Session) -> SessionState {
    if s.attention.as_ref().is_some_and(|a| a.reason == l::Reason::Done) {
        return SessionState::Done;
    }
    if let Some(x) = s.limit.as_ref().filter(|_| s.live.as_ref().is_none_or(|v| v.status == l::LiveStatus::Idle)) {
        return if x.again.is_some() { SessionState::GoesOn } else if x.resets > now() { SessionState::AtLimit } else { SessionState::LimitOver };
    }
    let Some(live) = &s.live else { return SessionState::Parked };
    match live.status {
        l::LiveStatus::Starting => SessionState::Starting,
        l::LiveStatus::Busy => SessionState::Busy,
        l::LiveStatus::Shell => SessionState::Shell,
        l::LiveStatus::Waiting => {
            let why = live.waiting_for.as_deref().unwrap_or_default().to_ascii_lowercase();
            if why.contains("permission") {
                SessionState::WaitingPermission
            } else if why.contains("dialog") {
                SessionState::WaitingDialog
            } else {
                SessionState::WaitingAnswer
            }
        }
        l::LiveStatus::Idle if live.place == l::Place::Here => SessionState::Ready,
        l::LiveStatus::Idle => SessionState::ReadyElsewhere,
    }
}
pub fn limit_kind(x: l::LimitKind) -> LimitKind {
    match x {
        l::LimitKind::FiveHour => LimitKind::FiveHours,
        l::LimitKind::SevenDay => LimitKind::Week,
    }
}
impl From<&l::Session> for Session {
    fn from(s: &l::Session) -> Self {
        Session {
            id: s.id.clone(),
            project_id: s.project_id.clone(),
            cwd: s.cwd.clone(),
            title: s.title.clone(),
            icon: s.icon.clone(),
            last_prompt: s.last_prompt.clone(),
            last_activity: s.last_activity,
            created_at: s.created_at,
            state: state_of(s),
            live: s.live.as_ref().map(|v| Live {
                status: match v.status {
                    l::LiveStatus::Starting => LiveStatus::Starting,
                    l::LiveStatus::Busy => LiveStatus::Busy,
                    l::LiveStatus::Idle => LiveStatus::Idle,
                    l::LiveStatus::Waiting => LiveStatus::Waiting,
                    l::LiveStatus::Shell => LiveStatus::Shell,
                },
                here: v.place == l::Place::Here,
                started_at: v.started_at,
                status_at: v.status_at,
                mem_mb: v.mem_mb.unwrap_or_default() as u32,
            }),
            pty_id: far(&s.pty_id),
            attention: s.attention.as_ref().map(|a| Attention {
                reason: match a.reason {
                    l::Reason::Waiting => AttentionReason::Waiting,
                    l::Reason::Done => AttentionReason::Done,
                },
                at: a.at,
            }),
            keep: s.keep,
            limit: s.limit.as_ref().map(|x| SessionLimit { kind: limit_kind(x.kind), resets: x.resets, at: x.at, again: x.again }),
        }
    }
}
impl From<&l::Asset> for Asset {
    fn from(a: &l::Asset) -> Self {
        Asset {
            own: l::bare(&a.id).starts_with('o'),
            id: a.id.clone(),
            project_id: a.project_id.clone(),
            name: a.name.clone(),
            path: a.path.clone(),
            kind: match a.kind {
                l::AssetKind::Image => AssetKind::Image,
                l::AssetKind::Pdf => AssetKind::Pdf,
                l::AssetKind::Markdown => AssetKind::Markdown,
                l::AssetKind::Html => AssetKind::Html,
                l::AssetKind::Text => AssetKind::Text,
                l::AssetKind::Table => AssetKind::Table,
                l::AssetKind::Office => AssetKind::Office,
                l::AssetKind::Video => AssetKind::Video,
                l::AssetKind::Audio => AssetKind::Audio,
                l::AssetKind::Model => AssetKind::Model,
                l::AssetKind::Other => AssetKind::Other,
            },
            by: author(a.by),
            at: a.at,
            size: a.size.max(0) as u64,
            session_id: far(&a.session_id),
        }
    }
}
impl From<&l::Link> for WebLink {
    fn from(x: &l::Link) -> Self {
        WebLink {
            id: x.id.clone(),
            project_id: x.project_id.clone(),
            url: x.url.clone(),
            title: x.title.clone(),
            pinned: x.pinned,
            manual: x.manual,
            by: author(x.by),
            at: x.at,
            session_id: far(&x.session_id),
        }
    }
}
impl From<&l::Site> for Site {
    fn from(x: &l::Site) -> Self {
        Site {
            id: x.id.clone(),
            project_id: x.project_id.clone(),
            name: x.name.clone(),
            url: x.url.clone(),
            domains: x.domains.clone(),
            is_protected: x.is_protected,
            has_password: x.has_password,
            edit_url: x.edit_url.clone(),
            at: x.at,
            manual: x.manual,
        }
    }
}
impl From<&l::Contact> for Contact {
    fn from(x: &l::Contact) -> Self {
        Contact {
            id: x.id.clone(),
            project_id: x.project_id.clone(),
            name: x.name.clone(),
            role: x.role.clone(),
            company: x.company.clone(),
            email: x.email.clone(),
            phone: x.phone.clone(),
            note: x.note.clone(),
        }
    }
}
impl From<&l::App> for RunningApp {
    fn from(x: &l::App) -> Self {
        RunningApp { id: x.id.clone(), project_id: x.project_id.clone(), port: x.port, url: x.url.clone(), title: x.title.clone(), process: x.process.clone(), session_id: far(&x.session_id) }
    }
}
impl From<&l::Script> for Script {
    fn from(x: &l::Script) -> Self {
        Script { project_id: x.project_id.clone(), dir: x.dir.clone(), name: x.name.clone(), command: x.command.clone() }
    }
}
impl From<&l::Meeting> for Meeting {
    fn from(m: &l::Meeting) -> Self {
        Meeting {
            id: m.id.clone(),
            project_id: m.project_id.clone(),
            name: m.name.clone(),
            at: m.at,
            duration_s: m.duration_s,
            audio: m.audio.iter().map(|a| MeetingAudio { kind: a.kind.clone(), file: a.file.clone(), offset_s: a.offset_s }).collect(),
            videos: m.videos.iter().map(|v| MeetingVideo { id: v.id.clone(), file: v.file.clone(), start_s: v.start_s, stop_s: v.stop_s, width: v.width as u32, height: v.height as u32 }).collect(),
            shots: m.shots.iter().map(|s| MeetingShot { id: s.id.clone(), file: s.file.clone(), annotated: s.annotated.clone(), at_s: s.t, description: s.description.clone() }).collect(),
            attention: m.attention.iter().map(|a| Span { start_s: a.start, end_s: a.end }).collect(),
            has_text: !m.transcript.is_empty(),
        }
    }
}
impl From<&l::Plan> for Plan {
    fn from(p: &l::Plan) -> Self {
        let mut days: Vec<i32> = p.days.iter().filter(|_| p.repeat == l::Repeat::Weekly).map(|d| (*d).into()).collect();
        days.sort_unstable();
        days.dedup();
        Plan {
            id: p.id.clone(),
            project_id: p.project_id.clone(),
            title: p.title.clone(),
            prompt: p.prompt.clone(),
            time: p.time.clone(),
            repeat: match p.repeat {
                l::Repeat::Once => Repeat::Once,
                l::Repeat::Daily => Repeat::Daily,
                l::Repeat::Workdays => Repeat::Workdays,
                l::Repeat::Weekly => Repeat::Weekly,
            },
            days,
            date: if p.repeat == l::Repeat::Once { p.date.clone() } else { String::new() },
            on: p.on,
            next: Some(p.next).filter(|t| p.on && *t > 0),
            runs: p
                .runs
                .iter()
                .map(|r| PlanRun {
                    at: r.at,
                    result: match r.result {
                        l::Outcome::Started => RunResult::Started,
                        l::Outcome::Skipped => RunResult::Skipped,
                        l::Outcome::Missed => RunResult::Missed,
                        l::Outcome::Failed => RunResult::Failed,
                    },
                    session_id: far(&r.session_id),
                    why: r.why.clone().map(Phrase::from),
                })
                .collect(),
        }
    }
}
impl TermInfo {
    pub fn new(x: &l::TermInfo, os: Os) -> Self {
        TermInfo {
            id: x.id.clone(),
            kind: if x.kind == l::TermKind::Claude { TermKind::Claude } else { TermKind::Shell },
            session_id: Some(x.session_id.clone()).filter(|x| !x.is_empty()),
            project_id: x.project_id.clone(),
            name: x.name.clone(),
            icon: x.icon.clone(),
            exited: x.exited,
            os,
        }
    }
}
/// Nur der Name des Proxys, zum Anzeigen
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    rest.split(['/', '#', '?']).next().unwrap_or_default().to_string()
}
impl From<l::Os> for Os {
    fn from(x: l::Os) -> Self {
        match x {
            l::Os::Windows => Os::Windows,
            l::Os::Linux => Os::Linux,
            l::Os::Macos => Os::Macos,
        }
    }
}
impl From<l::PeerInfo> for Peer {
    fn from(p: l::PeerInfo) -> Self {
        Peer {
            proxy_host: host_of(&p.proxy),
            id: p.id,
            name: p.name,
            color: p.color,
            status: match p.status {
                l::PeerStatus::Connected => PeerStatus::Connected,
                l::PeerStatus::Connecting => PeerStatus::Connecting,
                l::PeerStatus::Offline => PeerStatus::Offline,
                l::PeerStatus::Versions => PeerStatus::Versions,
                l::PeerStatus::Removed => PeerStatus::Removed,
            },
            said_removed: p.said_removed,
            since: p.since,
            last_seen: p.last_seen,
            proxy: p.proxy,
            proxy_error: p.proxy_error.map(Phrase::from),
            proxy_locked: p.proxy_locked,
            granted: p.granted.map(|g| Granted {
                projects: match g.projects {
                    l::Shared::None => Shared::Nothing,
                    l::Shared::Some => Shared::Selection,
                    l::Shared::All => Shared::All,
                },
                level: level(g.level),
            }),
            version: p.version,
            os: p.os.into(),
            indexing: p.indexing,
        }
    }
}
impl From<l::Pairing> for Pairing {
    fn from(p: l::Pairing) -> Self {
        Pairing {
            step: match p.step {
                l::PairStep::Connecting => PairStep::Connecting,
                l::PairStep::Compare => PairStep::Compare,
                l::PairStep::WaitForOther => PairStep::WaitingForOther,
            },
            peer_name: p.peer_name,
            code: p.code,
        }
    }
}

fn hidden(s: &State) -> HashSet<&str> {
    s.projects.iter().filter(|p| p.hidden).map(|p| p.id.as_str()).collect()
}
/// Wartendes zuerst, dann Fertiges, jeweils das Neueste oben (needsYou in renderer/store.ts)
fn needs<'a>(list: impl Iterator<Item = &'a l::Session>) -> Vec<Session> {
    let mut out: Vec<Session> = list.map(Session::from).collect();
    out.sort_by_key(|s| s.attention.as_ref().map_or((2, 0), |a| (u8::from(a.reason == AttentionReason::Done), -a.at)));
    out
}
pub fn needs_you(s: &State) -> Vec<Session> {
    let hidden = hidden(s);
    needs(s.sessions.iter().map(|x| &**x).filter(|x| x.attention.is_some() && !hidden.contains(x.project_id.as_str())))
}
pub fn board(s: &State, project: Option<&str>, limit: usize) -> Board {
    let hidden = hidden(s);
    let (mut waiting, mut working, mut rest, mut more) = (Vec::new(), Vec::new(), Vec::new(), 0);
    for x in s.sessions.iter() {
        match project {
            Some(p) if x.project_id != p => continue,
            None if hidden.contains(x.project_id.as_str()) => continue,
            _ => {}
        }
        if x.attention.is_some() {
            waiting.push(&**x);
        } else if x.live.as_ref().is_some_and(|v| matches!(v.status, l::LiveStatus::Busy | l::LiveStatus::Starting | l::LiveStatus::Shell)) {
            working.push(Session::from(&**x));
        } else if rest.len() < limit {
            rest.push(Session::from(&**x));
        } else {
            more += 1;
        }
    }
    Board { needs: needs(waiting.into_iter()), working, rest, more }
}
pub fn counts(s: &State, project: &str) -> Counts {
    macro_rules! n {
        ($name:ident) => {
            s.$name.iter().filter(|x| x.project_id == project).count() as u32
        };
    }
    Counts { sessions: n!(sessions), assets: n!(assets), apps: n!(apps), scripts: n!(scripts), sites: n!(sites), links: n!(links), contacts: n!(contacts), meetings: n!(meetings), plans: n!(plans) }
}
/// Wie renderer/rights.ts: id ist die Kennung von irgendetwas, das auf einem PC liegt
pub fn rights(s: &State, peers: &[l::PeerInfo], id: &str) -> Rights {
    let key = l::peer_of(id);
    let Some(peer) = peers.iter().find(|p| p.key == key) else {
        return Rights { online: false, may: false, work: false, plan: false, pc: String::new(), why: Some(say("remote.errRefused")) };
    };
    let at = s.projects.iter().find(|p| p.peer == peer.id).map(|p| p.level).or(peer.granted.map(|g| g.level));
    let (online, may) = (peer.status == l::PeerStatus::Connected, at == Some(l::Level::Work));
    let name = [("name", peer.name.as_str())];
    let why = if !online { Some(say_with("remote.farAway", &name)) } else if !may { Some(say_with("remote.farView", &name)) } else { None };
    Rights { online, may, work: online && may, plan: online && may && peer.can.iter().any(|c| c == "plan"), pc: peer.name.clone(), why }
}

/// Frisches zählt mehr, alte Treffer verschwinden nicht
fn recency(at: i64, now: i64) -> f64 {
    0.25 * (-((now - at).max(0) as f64) / (12.0 * 864e5)).exp()
}
/// Wie das Sprungfeld am Desktop (renderer/Palette.tsx): Titel, notfalls mit Projektnamen; Laufendes und Frisches weiter oben
pub fn jump(s: &State, q: &str, limit: usize, now: i64) -> Found {
    let (query, hidden) = (Query::new(q), hidden(s));
    let name: HashMap<&str, &str> = s.projects.iter().map(|p| (p.id.as_str(), p.name.as_str())).collect();
    let mut sessions: Vec<(f64, &l::Session)> = Vec::new();
    for x in s.sessions.iter().filter(|x| !hidden.contains(x.project_id.as_str())) {
        let v = query.score(&x.title).max(query.score(&format!("{} {}", name.get(x.project_id.as_str()).unwrap_or(&""), x.title)) * 0.9);
        if v > 0.0 {
            sessions.push((v + if x.live.is_some() { 0.08 } else { 0.0 } + recency(x.last_activity, now), x));
        }
    }
    let mut projects: Vec<(f64, &l::Project)> = s.projects.iter().map(|p| (query.score(&p.name), &**p)).filter(|x| x.0 > 0.0).map(|(v, p)| (v + recency(p.last_activity, now), p)).collect();
    sessions.sort_by(|a, b| b.0.total_cmp(&a.0));
    projects.sort_by(|a, b| b.0.total_cmp(&a.0));
    Found { projects: projects.iter().take(limit).map(|x| x.1.into()).collect(), sessions: sessions.iter().take(limit).map(|x| x.1.into()).collect() }
}
