//! Was die Apps zu sehen bekommen: fertige, unveränderliche Einträge. Zeiten sind Millisekunden seit 1970, Kennungen tragen vorne schon den
//! Kurznamen ihrer Gegenstelle (`@k3f9q2mzt1~…`, wie `werkbank/src/shared/peer.ts`).
//! Drei Namen heißen anders als am Desktop, weil es sie in SwiftUI und Foundation schon gibt: `Phrase` (Text), `WebLink` (Link), `UploadProgress`.
use std::collections::HashMap;

/// Ein Textbaustein aus `texte/`, den erst die App in ihre Sprache übersetzt. Zahlen stehen als Ziffernfolge in `params`; `n` bestimmt die Mehrzahl.
/// Fremdes, das niemand übersetzt (eine Meldung von Windows), kommt als `app.plain` mit `text`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Phrase {
    pub key: String,
    pub params: HashMap<String, String>,
}

/// Was nicht ging, mit dem Satz für den Menschen: dieselben Schlüssel wie am Desktop (`remote.errOffline` …)
#[derive(Debug, Clone, PartialEq, uniffi::Error)]
pub enum Fail {
    Failed { phrase: Phrase },
}
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Fail::Failed { phrase } = self;
        // Nur der Schlüssel: In den Werten stehen Namen und Pfade, und dieser Text landet gern in Protokollen
        f.write_str(&phrase.key)
    }
}
impl std::error::Error for Fail {}

/// Der Sicherheitsspeicher des Geräts gibt den Schlüssel nicht her
#[derive(Debug, Clone, PartialEq, uniffi::Error)]
pub enum KeyError {
    /// Gerade gesperrt; nach dem Entsperren geht es wieder
    Locked,
    /// Weg, etwa nach dem Zurücksetzen der Gerätesperre: Alle Kopplungen sind damit hinfällig
    Lost,
    Other { reason: String },
}
impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            KeyError::Locked => "gesperrt",
            KeyError::Lost => "weg",
            KeyError::Other { .. } => "Schlüsselspeicher",
        })
    }
}
impl std::error::Error for KeyError {}
/// Wirft die App etwas anderes als KeyError, soll das keinen Absturz auslösen
impl From<uniffi::UnexpectedUniFFICallbackError> for KeyError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        KeyError::Other { reason: e.reason }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Options {
    /// Ordner für Kopplungen und den letzten Stand; von Sicherungen des Systems ausgenommen
    pub data_dir: String,
    /// Ordner für Kopien von Dateien, darf jederzeit geleert werden
    pub cache_dir: String,
    /// Name des Geräts, solange der Mensch keinen vergeben hat
    pub device_name: String,
    /// Version der App
    pub version: String,
}

/// Was sich geändert hat; die App fragt genau diese Listen neu ab
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Part {
    /// Projekte und Sitzungen
    Sessions,
    /// Assets, Links, Sitebin-Seiten, Ansprechpartner, Meetings
    Finds,
    /// Laufende Apps und Startbefehle
    Apps,
    /// Offene Terminals
    Terms,
    /// Gegenstellen: Zustand, Name, Recht
    Peers,
    Pairing,
    /// Name dieses Geräts
    Settings,
    /// Limits der Claude-Konten: `accounts`. Tokens fragt die App selbst nach, solange jemand hinsieht
    Usage,
    /// Zeitpläne
    Plans,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MessageKind {
    Info,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Level {
    /// Nur ansehen
    View,
    /// Agents und Terminals bedienen
    Work,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Project {
    pub id: String,
    /// Ganze Kennung der Gegenstelle, auf der es liegt (`Peer.id`)
    pub peer: String,
    pub name: String,
    pub root: String,
    pub dirs: Vec<String>,
    /// 0 bis 11, eine der zwölf Emaille-Farben
    pub hue: u8,
    /// Zwei Buchstaben für die Marke
    pub mark: String,
    pub pinned: bool,
    pub hidden: bool,
    pub last_activity: i64,
    /// Die Gegenstelle ist gerade nicht erreichbar: Liste und Namen stehen noch, öffnen lässt sich nichts
    pub offline: bool,
    pub level: Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LiveStatus {
    Starting,
    Busy,
    Idle,
    Waiting,
    /// Ein Befehl läuft im Hintergrund weiter
    Shell,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Live {
    pub status: LiveStatus,
    /// Läuft in Werkbank; sonst in einem fremden Terminal auf dem PC, dann lässt sie sich nur „hierher holen“
    pub here: bool,
    pub started_at: i64,
    pub status_at: i64,
    pub mem_mb: u32,
}
/// Was mit der Sitzung los ist, in einem Wort. `state_key` liefert den Text dazu
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SessionState {
    /// Fertig und noch nicht angesehen
    Done,
    WaitingPermission,
    WaitingDialog,
    WaitingAnswer,
    Starting,
    Busy,
    Shell,
    Ready,
    ReadyElsewhere,
    Parked,
    /// Am Limit stehen geblieben: `common.statusLimit`, {when} aus `limit.resets`. Diese drei treten an die Stelle von Ready, ReadyElsewhere und Parked; ob sie offen ist, sagt `live`
    AtLimit,
    /// Das Limit hat neu begonnen, sie steht noch: `common.statusLimitOver`
    LimitOver,
    /// Macht nach dem Limit von selbst weiter: `common.statusGoesOn`, {when} aus `limit.again`
    GoesOn,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AttentionReason {
    Waiting,
    Done,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Attention {
    pub reason: AttentionReason,
    pub at: i64,
}
/// Am Limit stehen geblieben und seither nicht weitergelaufen
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SessionLimit {
    pub kind: LimitKind,
    /// Wann es laut Claude neu beginnt; das kann schon vorbei sein
    pub resets: i64,
    /// Seit wann sie steht
    pub at: i64,
    /// Dann macht sie von selbst weiter: `set_go_on` schaltet es ein und aus
    pub again: Option<i64>,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Session {
    pub id: String,
    pub project_id: String,
    pub cwd: String,
    pub title: String,
    /// Das Zeichen von Claude Code: ✳ bereit, ◐ oder ◑ arbeitet (die App wechselt zwischen beiden)
    pub icon: String,
    pub last_prompt: String,
    pub last_activity: i64,
    pub created_at: i64,
    pub state: SessionState,
    /// Fehlt, wenn sie geparkt ist
    pub live: Option<Live>,
    /// Ihr Terminal, wenn sie in Werkbank läuft: damit `attach`
    pub pty_id: Option<String>,
    /// Braucht dich
    pub attention: Option<Attention>,
    /// Nie automatisch parken
    pub keep: bool,
    pub limit: Option<SessionLimit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AssetKind {
    Image,
    Pdf,
    Markdown,
    Html,
    Text,
    Table,
    Office,
    Video,
    Audio,
    Model,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Author {
    You,
    Claude,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Asset {
    pub id: String,
    pub project_id: String,
    pub name: String,
    /// Pfad auf dem PC; leer bei Bildern, die nur im Verlauf stecken
    pub path: String,
    pub kind: AssetKind,
    pub by: Author,
    pub at: i64,
    pub size: u64,
    pub session_id: Option<String>,
    /// Liegt in Werkbanks eigenem Asset-Ordner: Entfernen legt sie in den Papierkorb, sonst verschwindet nur der Eintrag
    pub own: bool,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WebLink {
    pub id: String,
    pub project_id: String,
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub manual: bool,
    pub by: Author,
    pub at: i64,
    pub session_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Site {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub url: String,
    pub domains: Vec<String>,
    pub is_protected: bool,
    /// Das Passwort ist am PC gespeichert: `site_password` holt es
    pub has_password: bool,
    /// Leer, wenn unbekannt
    pub edit_url: String,
    pub at: i64,
    pub manual: bool,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Contact {
    /// Leer beim Anlegen
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub role: String,
    pub company: String,
    pub email: String,
    pub phone: String,
    pub note: String,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RunningApp {
    pub id: String,
    pub project_id: String,
    pub port: u16,
    /// Adresse auf dem PC; `local_url` macht daraus eine, die hier geht
    pub url: String,
    pub title: String,
    pub process: String,
    pub session_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Script {
    pub project_id: String,
    pub dir: String,
    pub name: String,
    pub command: String,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MeetingAudio {
    /// mic oder system
    pub kind: String,
    pub file: String,
    pub offset_s: f64,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MeetingVideo {
    pub id: String,
    pub file: String,
    pub start_s: f64,
    pub stop_s: f64,
    pub width: u32,
    pub height: u32,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MeetingShot {
    pub id: String,
    pub file: String,
    /// Dasselbe Bild mit Markierungen; leer, wenn keine
    pub annotated: String,
    pub at_s: f64,
    pub description: String,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Span {
    pub start_s: f64,
    pub end_s: f64,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Meeting {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub at: i64,
    pub duration_s: f64,
    pub audio: Vec<MeetingAudio>,
    pub videos: Vec<MeetingVideo>,
    pub shots: Vec<MeetingShot>,
    /// Stellen, die jemand als wichtig markiert hat
    pub attention: Vec<Span>,
    /// Gibt es einen Text dazu: `meeting_text`
    pub has_text: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Repeat {
    /// Am `date`
    Once,
    Daily,
    /// Montag bis Freitag
    Workdays,
    /// An den `days`
    Weekly,
}
/// Ein Auftrag, den der PC zu einer Zeit selbst startet. Uhrzeit und Tage gelten in der Ortszeit jenes PCs (`plan.timeThere`)
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Plan {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub prompt: String,
    /// HH:MM
    pub time: String,
    pub repeat: Repeat,
    /// Nur bei Weekly: 1 = Montag bis 7 = Sonntag, aufsteigend
    pub days: Vec<i32>,
    /// Nur bei Once: JJJJ-MM-TT, sonst leer
    pub date: String,
    pub on: bool,
    /// Nächster Lauf, wie ihn der PC berechnet hat; fehlt, wenn keiner mehr kommt. Nie selbst rechnen: Dort kann eine andere Zeitzone gelten
    pub next: Option<i64>,
    /// Die letzten fünf Läufe, der neueste zuerst
    pub runs: Vec<PlanRun>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RunResult {
    /// `plan.started`
    Started,
    /// `plan.skipped`
    Skipped,
    /// Der PC lief nicht: `plan.missed`
    Missed,
    /// `plan.notStarted`
    Failed,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlanRun {
    /// Wann er dran war
    pub at: i64,
    pub result: RunResult,
    /// Die Sitzung dazu; sie kann inzwischen ausgeblendet sein, dann kennt `session` sie nicht
    pub session_id: Option<String>,
    /// Der Satz, warum nicht
    pub why: Option<Phrase>,
}
/// Was der Mensch eingibt. Was nicht zu `repeat` gehört, darf stehen bleiben: Der Kern lässt es weg
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlanInput {
    /// Fehlt = neu
    pub id: Option<String>,
    pub project_id: String,
    /// Leer = der Anfang des Auftrags
    pub title: String,
    pub prompt: String,
    /// HH:MM
    pub time: String,
    pub repeat: Repeat,
    /// Wie in `Plan`; `Vec<u8>` wäre in Kotlin und Swift kein Feld von Zahlen, sondern rohe Bytes
    pub days: Vec<i32>,
    /// JJJJ-MM-TT
    pub date: String,
    pub on: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TermKind {
    Claude,
    Shell,
}
/// Betriebssystem eines PCs. Sagt er es nicht, ist es Windows: So alt sind nur Werkbanken unter Windows
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Os {
    Windows,
    Linux,
    Macos,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TermInfo {
    pub id: String,
    pub kind: TermKind,
    pub session_id: Option<String>,
    pub project_id: String,
    pub name: String,
    pub icon: String,
    pub exited: bool,
    /// Betriebssystem des PCs, auf dem es läuft
    pub os: Os,
}

/// Die Tafel, fertig sortiert und geteilt
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Board {
    /// Braucht dich: Wartendes zuerst, dann Fertiges, jeweils das Neueste oben
    pub needs: Vec<Session>,
    /// Arbeitet gerade
    pub working: Vec<Session>,
    /// Alles andere, das Neueste oben, höchstens `limit`
    pub rest: Vec<Session>,
    /// So viele stehen noch dahinter
    pub more: u32,
}
/// Wie viel in jedem Bereich eines Projekts liegt
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Counts {
    pub sessions: u32,
    pub assets: u32,
    pub apps: u32,
    pub scripts: u32,
    pub sites: u32,
    pub links: u32,
    pub contacts: u32,
    pub meetings: u32,
    pub plans: u32,
}
/// Treffer beim Springen, die besten zuerst
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Found {
    pub projects: Vec<Project>,
    pub sessions: Vec<Session>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PeerStatus {
    Connected,
    Connecting,
    Offline,
    /// Eine Seite ist zu alt
    Versions,
    /// Die andere Seite hat die Verbindung aufgehoben; bleibt stehen, bis der Mensch sie wegklickt
    Removed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Shared {
    Nothing,
    Selection,
    /// Alle Projekte, auch künftige
    All,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Granted {
    pub projects: Shared,
    pub level: Level,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Peer {
    pub id: String,
    /// Selbst vergebener Name, sonst der, den sich der PC gibt
    pub name: String,
    /// Leer = keine eigene Punktfarbe, sonst #RRGGBB
    pub color: String,
    pub status: PeerStatus,
    /// Der Proxy sagt, der PC habe getrennt, und kann es nicht belegen: mit `remote.saidRemoved` anzeigen, Trennen anbieten. Stimmt es nicht, kommt er von selbst wieder
    pub said_removed: bool,
    pub since: i64,
    pub last_seen: i64,
    pub proxy: String,
    /// Nur der Name des Proxys, zum Anzeigen
    pub proxy_host: String,
    /// Warum der Proxy nicht erreichbar ist
    pub proxy_error: Option<Phrase>,
    /// Der Proxy verlangt einen Zugangscode, der hier fehlt oder nicht (mehr) gilt: `proxy_error` sagt, was davon, `set_proxy_code` behebt es
    pub proxy_locked: bool,
    /// Was ich dort darf; fehlt, solange unbekannt
    pub granted: Option<Granted>,
    /// Version der Werkbank dort, leer solange unbekannt
    pub version: String,
    /// Bleibt gespeichert, stimmt also schon vor der ersten Verbindung nach dem Start
    pub os: Os,
    /// Fortschritt ihres Verlaufs-Index, 1 = fertig: Bis dahin findet die Suche noch nicht alles
    pub indexing: f64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PairStep {
    Connecting,
    /// Ziffern vergleichen: `code` steht da, die Antwort geht an `confirm`
    Compare,
    /// Hier bestätigt, drüben noch nicht
    WaitingForOther,
}
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct Pairing {
    pub step: PairStep,
    pub peer_name: String,
    /// Sechs Ziffern. Nur anzeigen, nie protokollieren
    pub code: String,
}
impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pairing").field("step", &self.step).field("peer_name", &self.peer_name).field("code", &format_args!("{} Zeichen", self.code.len())).finish()
    }
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Device {
    pub id: String,
    pub name: String,
}
/// Ein brauchbarer Einladungslink. Alles andere kommt als Fehler mit dem Satz dazu, ein fremder QR-Code als `app.errForeignCode`
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LinkInfo {
    /// Über diesen Proxy geht es. Auch für `set_proxy_code`, falls `join` am Zugangscode scheitert (`remote.relayCodeNeeded`, `relayCodeWrong`, `relayCodeExpired`)
    pub proxy_host: String,
    /// Der Link bringt den Zugangscode des Proxys mit
    pub has_code: bool,
}

/// Was sich mit etwas gerade machen lässt. Verbotenes lehnt der PC ohnehin ab; hier geht es darum, es gar nicht erst anzubieten.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Rights {
    pub online: bool,
    /// Dort ist „Arbeiten“ freigegeben, auch wenn der PC gerade weg ist
    pub may: bool,
    /// Jetzt sofort starten, schreiben, ändern
    pub work: bool,
    /// Zeitpläne ändern und `set_go_on`. Geht `work`, das hier aber nicht, ist die Werkbank dort zu alt: `plan.needsUpdate` mit `pc` als {name}
    pub plan: bool,
    /// Name des PCs
    pub pc: String,
    /// Der Satz dazu, wenn etwas nicht geht
    pub why: Option<Phrase>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct NewSession {
    pub pty_id: String,
    pub session_id: String,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Turn {
    pub by: Author,
    /// Markdown
    pub text: String,
    pub at: i64,
    /// Arbeitsschritte zwischen dieser und der vorigen Nachricht
    pub tools: u32,
    pub images: u32,
    /// Subagents, die Claude zwischen der vorigen und dieser Antwort gestartet hat, in dieser Reihenfolge
    #[uniffi(default)]
    pub agents: Vec<AgentRun>,
    /// Kennungen von Assets, die zu dieser Stelle gehören, höchstens 12. Was der Stand (noch) nicht kennt, zeigt die App nicht; es kann nachkommen
    #[uniffi(default)]
    pub assets: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AgentStatus {
    Running,
    Done,
    Stopped,
}
/// Ein Subagent im Verlauf
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AgentRun {
    /// Gilt nur zusammen mit der Sitzung, siehe `agent_history`
    pub id: String,
    /// Womit Claude ihn beauftragt hat, in wenigen Wörtern; sonst seine Art; leer = beides nicht bekannt
    pub title: String,
    /// Etwa „Explore“; leer = nicht bekannt
    pub kind: String,
    /// Name zum Anzeigen, etwa „Sonnet 5.6“; leer = noch keine Antwort
    pub model: String,
    pub at: i64,
    /// Wann er zuletzt etwas getan hat
    pub until: i64,
    pub status: AgentStatus,
    pub steps: u32,
}
/// Was seit der letzten Antwort geschieht, solange noch keine neue dasteht. Ob die Sitzung noch arbeitet, sagt `Session.live`
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Meanwhile {
    pub at: i64,
    pub tools: u32,
    pub agents: Vec<AgentRun>,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct History {
    pub turns: Vec<Turn>,
    /// Damit geht es bei Älterem weiter; 0 = Anfang erreicht
    pub before: u64,
    /// Nur am Ende des Verlaufs
    #[uniffi(default)]
    pub now: Option<Meanwhile>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LimitKind {
    FiveHours,
    Week,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct UsageLimit {
    pub kind: LimitKind,
    /// Verbraucht in Prozent, kann über 100 liegen
    pub used: f64,
    /// Wann es neu beginnt
    pub resets: i64,
    /// Wann Claude den Wert gemeldet hat: Ist der PC aus, wird er alt
    pub at: i64,
}
/// Ein Claude-Konto. Benutzen es mehrere PCs, ist es trotzdem ein Eintrag mit dem jüngsten Wert
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ClaudeAccount {
    pub id: String,
    /// Name der Organisation, oft leer
    pub name: String,
    /// Tarif, etwa „Max“
    pub plan: String,
    /// Das höhere seiner Limits
    pub used: f64,
    /// Fünf Stunden vor Woche; nicht jeder Tarif hat beide
    pub limits: Vec<UsageLimit>,
    /// Namen der PCs, auf denen es benutzt wird
    pub pcs: Vec<String>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct Tokens {
    pub output: i64,
    /// Anteil der Agents an `output`
    pub agents: i64,
    /// Neue Eingabe, ohne Cache
    pub input: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct UsageShare {
    /// Projekt, Sitzung oder Modell. Bei Projekten leer = gehört zu keinem (`usage.noProject`)
    pub id: String,
    /// Fertig zum Anzeigen, etwa „Opus 5.6“
    pub name: String,
    /// Nur bei Sitzungen
    pub project_id: String,
    pub sum: Tokens,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Usage {
    /// Älteste gezählte Stunde, 0 = noch keine: Anfang für „Gesamt“
    pub since: i64,
    /// Unter 1 lesen die PCs ihre Verläufe noch, dann fehlt etwas
    pub ready: f64,
    /// Eine Summe je Abschnitt zwischen zwei Grenzen
    pub bars: Vec<Tokens>,
    pub sum: Tokens,
    /// Das Größte zuerst, zusammen die ganze Summe
    pub projects: Vec<UsageShare>,
    /// Die 100 größten je PC, die dort noch in der Liste stehen
    pub sessions: Vec<UsageShare>,
    pub models: Vec<UsageShare>,
    /// Welcher PC fehlt oder nur einen Teil zählt, ein Satz je PC
    pub notes: Vec<Phrase>,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SearchHit {
    pub session_id: String,
    pub text: String,
    pub at: i64,
}
/// Fundstelle in einer Antwort von Claude. `history(session_id, before)` endet mit dem Abschnitt, in dem sie steht: Es ist die Nachricht von Claude mit demselben `at`.
/// Fehlt sie dort, ist die Stelle weg (`session.spotGone`)
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AnswerHit {
    pub session_id: String,
    /// Ausschnitt rund um die Stelle, schon ohne Zeichen für fett, Code und Tabellen
    pub text: String,
    pub at: i64,
    pub before: u64,
    /// Die Wörter stehen genau so hintereinander da
    pub exact: bool,
}
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Folders {
    pub dir: String,
    /// Leer ganz oben
    pub parent: String,
    pub dirs: Vec<String>,
}
/// Nur was gesetzt ist, ändert sich. Farbe, Anheften und Ausblenden bleiben auf diesem Gerät, Name und Ordner gelten am PC.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct ProjectChange {
    #[uniffi(default)]
    pub name: Option<String>,
    #[uniffi(default)]
    pub dirs: Option<Vec<String>>,
    #[uniffi(default)]
    pub hue: Option<u8>,
    #[uniffi(default)]
    pub pinned: Option<bool>,
    #[uniffi(default)]
    pub hidden: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FileKind {
    Asset,
    /// Verkleinertes Vorschaubild eines Bildes
    Thumb,
    /// Datei einer Aufnahme; `rel` ist ihr Name dort
    Meeting,
}
