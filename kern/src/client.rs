//! Die Schnittstelle der Apps. Listen gehen fertig hinaus, alles Langsame ist `async`, jeder Fehler trägt seinen Satz.
use crate::{
    answers,
    bell::Bell,
    cache::{self, Cache},
    demo::Demo,
    engine::{Engine, Sent},
    local::Local,
    plan,
    rt::{Leash, finish, now, rt, while_wanted},
    say::*,
    term::{Eyes, Term, lock},
    traits::*,
    types::*,
    unsent::Unsent,
    usage, view,
};
use leitung::{self as l, Hub, State};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use tokio::time::{Instant, sleep};

type Outcome<T> = Result<T, Fail>;

/// So viele offene Terminals merkt sich der Kern je PC. Ein Mensch kommt nie dorthin, eine Gegenstelle in fremder Hand füllte sonst den Speicher
const TERMS: usize = 1000;
/// Wie groß eine Kopie werden darf, sagt nicht die Gegenstelle. Assets wie am Desktop: doppelt so groß wie gemeldet, mindestens 200 MB
const COPY: u64 = 200_000_000;
/// Darüber hinaus geht am Handy nichts; Videos laufen ohnehin als Strom
const COPY_MOST: u64 = 1024 * 1024 * 1024;
/// Vorschaubilder holt die App von selbst, sobald sie zu sehen sind. Der PC macht sie höchstens 480 Punkte breit, nur ein SVG kommt, wie es ist
const COPY_THUMB: u64 = 8_000_000;

/* ---------------------------------------------------------------- Kern */

/// Was die Leitung zuletzt meldete, zum Vergleichen
#[derive(Default)]
struct Last {
    state: Arc<State>,
    peers: Vec<l::PeerInfo>,
    pairing: Option<l::Pairing>,
    name: String,
}
pub struct Core {
    pub engine: Arc<dyn Engine>,
    bell: Bell,
    last: Mutex<Last>,
    terms: Mutex<HashMap<String, l::TermInfo>>,
    cache: Cache,
    local: Local,
    pub eyes: Arc<Eyes>,
    /// Je Shell der Text, dessen Enter noch auf die Quittung wartet
    pub prompts: Mutex<HashMap<String, String>>,
    /// Je Terminal, ob das Programm darin beim Abhängen Einfügeklammern verstand. Wer mit `resume` wiederkommt, bekommt den Schalter dafür nicht noch einmal
    pub brackets: Mutex<HashMap<String, bool>>,
    refused: Mutex<Option<Refused>>,
    /// Wartet auf das nächste Limit, das neu beginnt
    limits: Mutex<Option<Leash<()>>>,
    /// Die App ist vorne (oder ihr Dienst hält sie wach). Wer das ändert oder danach auflegt, hält die Sperre dabei
    front: Mutex<bool>,
}
/// Zugangscode aus einem Link, den der Proxy abgelehnt hat
struct Refused {
    host: String,
    code: String,
    /// Der Mensch hat danach selbst einen eingetragen: Der geht vor, wenn derselbe Link noch einmal kommt
    replaced: bool,
}
/// Nimmt Meldungen der Leitung an. Der Kern entsteht erst nach ihr und kann vor ihr enden, darum der lose Bezug
#[derive(Default)]
pub struct Ears(OnceLock<Weak<Core>>);
impl Ears {
    fn core(&self) -> Option<Arc<Core>> {
        self.0.get()?.upgrade()
    }
}
impl l::Events for Ears {
    fn changed(&self) {
        if let Some(c) = self.core() {
            c.changed();
        }
    }
    fn message(&self, kind: l::MessageKind, text: l::Msg) {
        if let Some(c) = self.core() {
            c.bell.message(if kind == l::MessageKind::Info { MessageKind::Info } else { MessageKind::Error }, text.into());
        }
    }
    fn unsent(&self, mut lost: l::Unsent) {
        if let Some(c) = self.core() {
            let prompt = lock(&c.prompts).remove(&lost.pty_id);
            if prompt.is_some_and(|p| lost.text.ends_with(&p)) {
                lost.text.push('\r');
                lost.chars += 1;
            }
            c.bell.unsent(Unsent::new(lost, &c));
        }
    }
    fn term(&self, t: l::TermInfo) {
        if let Some(c) = self.core() {
            keep_term(&mut lock(&c.terms), t);
            c.bell.changed(Part::Terms);
        }
    }
    fn terms(&self, peer: &str, list: Vec<l::TermInfo>) {
        if let Some(c) = self.core() {
            let mut all = lock(&c.terms);
            all.retain(|id, _| l::peer_of(id) != peer);
            list.into_iter().filter(|t| l::peer_of(&t.id) == peer).for_each(|t| keep_term(&mut all, t));
            drop(all);
            c.bell.changed(Part::Terms);
        }
    }
    fn exit(&self, e: l::TermExit) {
        if let Some(c) = self.core() {
            lock(&c.terms).remove(&e.pty_id);
            c.bell.changed(Part::Terms);
        }
    }
}

fn keep_term(all: &mut HashMap<String, l::TermInfo>, t: l::TermInfo) {
    if t.exited {
        all.remove(&t.id);
    } else if all.contains_key(&t.id) || all.keys().filter(|id| l::peer_of(id) == l::peer_of(&t.id)).count() < TERMS {
        all.insert(t.id.clone(), t);
    }
}

impl Core {
    /// Was liegen blieb, weil das Gerät schlief, geht nicht mehr hinaus, sondern wird gemeldet wie alles, was nicht ankam
    pub fn too_late(self: &Arc<Self>, pty: &str, text: String) {
        self.unsent(Unsent::new(l::Unsent { pty_id: pty.into(), chars: text.chars().count() as u64, text, why: self.unreachable(pty) }, self));
    }
    pub fn unsent(&self, lost: Arc<Unsent>) {
        self.bell.unsent(lost);
    }
    pub fn unreachable(&self, id: &str) -> l::Msg {
        l::Msg::with("remote.errOffline", "name", self.pc_of(id))
    }
    pub fn pc_of(&self, id: &str) -> String {
        self.engine.peers().into_iter().find(|p| p.key == l::peer_of(id)).map(|p| p.name).unwrap_or_default()
    }
    fn shell_known(&self, pty: &str) -> Option<bool> {
        lock(&self.terms).get(pty).map(|t| t.kind == l::TermKind::Shell)
    }
    /// Seit wann die Sitzung in diesem Terminal auf eine Antwort wartet. Some(None) = gerade nicht. None = der Kern kennt dort keine
    pub fn asks(&self, pty: &str) -> Option<Option<i64>> {
        let s = self.engine.state();
        let live = s.sessions.iter().find(|s| s.pty_id.as_deref() == Some(pty))?.live.as_ref()?;
        // Beim Starten fragt Claude, ob es dem Ordner trauen darf
        Some(matches!(live.status, l::LiveStatus::Waiting | l::LiveStatus::Starting).then_some(live.status_at))
    }
    /// Läuft dort eine Shell? Kennt der Kern das Terminal noch nicht, fragt er nach. None = auch danach weiß es niemand
    pub async fn shell(&self, pty: &str) -> Option<bool> {
        if self.shell_known(pty).is_none() {
            if self.engine.state().sessions.iter().any(|s| s.pty_id.as_deref() == Some(pty)) {
                return Some(false);
            }
            self.ask_terms().await;
        }
        self.shell_known(pty)
    }
    /// Eine Shell nimmt keinen Auftrag an, und bei Claude darf keiner ungeprüft hinaus. Im Zweifel ist es Claude
    pub async fn is_shell(&self, pty: &str) -> bool {
        self.shell(pty).await == Some(true)
    }
    fn new(engine: Arc<dyn Engine>, ears: &Ears, watcher: Arc<dyn Watcher>, cache_dir: PathBuf) -> Arc<Self> {
        let _in = rt().enter();
        let core = Arc::new(Core { eyes: Eyes::new(engine.clone()), local: Local::new(engine.clone()), engine, bell: Bell::new(watcher), last: Mutex::default(), terms: Mutex::default(), prompts: Mutex::default(), brackets: Mutex::default(), cache: Cache::new(cache_dir), refused: Mutex::default(), limits: Mutex::default(), front: Mutex::default() });
        let _ = ears.0.set(Arc::downgrade(&core));
        core.look(false);
        core
    }
    /// Vergleicht mit dem letzten Mal. Unveränderte Listen sind dasselbe Arc, das Vergleichen kostet also nichts
    fn look(self: &Arc<Self>, tell: bool) {
        let next = Last { state: self.engine.state(), peers: self.engine.peers(), pairing: self.engine.pairing(), name: self.engine.device().name };
        let was = std::mem::replace(&mut *lock(&self.last), next);
        let now = lock(&self.last);
        let (a, b) = (&was.state, &now.state);
        macro_rules! moved { ($($x:ident)|*) => { false $(|| !Arc::ptr_eq(&a.$x, &b.$x))* } }
        let online = |x: &Last| x.peers.iter().filter(|p| p.status == l::PeerStatus::Connected).map(|p| p.id.clone()).collect::<Vec<_>>();
        let (before, after) = (online(&was), online(&now));
        for (yes, part) in [
            (moved!(projects | sessions), Part::Sessions),
            (moved!(assets | links | sites | contacts | meetings), Part::Finds),
            (moved!(apps | scripts), Part::Apps),
            (before != after, Part::Terms),
            (was.peers != now.peers, Part::Peers),
            (was.pairing != now.pairing, Part::Pairing),
            (was.name != now.name, Part::Settings),
            (moved!(accounts), Part::Usage),
            (moved!(plans), Part::Plans),
        ] {
            if yes && tell {
                self.bell.changed(part);
            }
        }
        if moved!(sessions) {
            self.watch_limits(b);
        }
        // Aufgehoben, von welcher Seite auch immer: Die Kopien liegen unverschlüsselt da und gehen sofort, auch wenn es geschah, während die App zu war
        let bound = |x: &Last, id: &str| x.peers.iter().any(|p| p.id == id && p.status != l::PeerStatus::Removed);
        for p in was.peers.iter().chain(&now.peers).filter(|p| !bound(&now, &p.id) && (bound(&was, &p.id) || was.peers.iter().all(|q| q.id != p.id))) {
            let (core, key) = (self.clone(), p.key.clone());
            lock(&self.terms).retain(|id, _| l::peer_of(id) != key);
            rt().spawn_blocking(move || core.cache.forget(&key));
        }
    }
    /// Beginnt ein Limit neu, ändert sich drüben nichts, wohl aber `Session::state`
    fn watch_limits(self: &Arc<Self>, s: &State) {
        let next = |s: &State| s.sessions.iter().filter_map(|x| x.limit.as_ref()).filter(|x| x.again.is_none() && x.resets > now()).map(|x| x.resets).min();
        let core = Arc::downgrade(self);
        *lock(&self.limits) = next(s).map(|mut at| {
            Leash(rt().spawn(async move {
                loop {
                    // In Stücken: Schläft das Gerät, bleibt diese Uhr stehen und die der Wand nicht
                    sleep(Duration::from_millis((at - now()).clamp(5, 30_000) as u64)).await;
                    if now() < at {
                        continue;
                    }
                    let Some(c) = core.upgrade() else { return };
                    c.bell.changed(Part::Sessions);
                    let Some(n) = next(&c.engine.state()) else { return };
                    at = n;
                }
            }))
        });
    }
    fn changed(self: &Arc<Self>) {
        // Die Leitung meldet sich aus einem eigenen Thread, und ein wieder geöffneter Port braucht die Laufzeit
        let _in = rt().enter();
        let state = self.engine.state();
        self.local.keep(&state);
        self.look(true);
    }
    /// Nur dazu, nichts weg: Wer gerade nicht antwortet, fehlt in dieser Liste. Was es nicht mehr gibt, sagt die Leitung mit `Events::terms`
    async fn ask_terms(&self) {
        let Ok(list) = self.engine.call("terms", json!([])).await else { return };
        let list: Vec<l::TermInfo> = serde_json::from_value(list).unwrap_or_default();
        let mut all = lock(&self.terms);
        list.into_iter().for_each(|t| keep_term(&mut all, t));
        drop(all);
        self.bell.changed(Part::Terms);
    }
    /// Kopie einer Datei auf diesem Gerät
    async fn copy(&self, kind: l::FileKind, id: String, rel: Option<String>) -> Outcome<PathBuf> {
        let state = self.engine.state();
        let (name, sign, most) = match kind {
            l::FileKind::Meeting => {
                let m = state.meetings.iter().find(|m| m.id == id).ok_or_else(|| fail("remote.errRefused"))?;
                let rel = rel.as_deref().unwrap_or_default();
                (rel.rsplit(['/', '\\']).next().unwrap_or_default().to_string(), cache::sign(&["m", &id, rel, &m.at.to_string()]), COPY_MOST)
            }
            _ => {
                let a = state.assets.iter().find(|a| a.id == id).ok_or_else(|| fail("remote.errRefused"))?;
                let thumb = kind == l::FileKind::Thumb;
                let most = if thumb { COPY_THUMB } else { (a.size.max(0) as u64).saturating_mul(2).clamp(COPY, COPY_MOST) };
                (if thumb { "vorschau".into() } else { a.name.clone() }, cache::sign(&[if thumb { "t" } else { "a" }, &id, &a.at.to_string(), &a.size.to_string()]), most)
            }
        };
        // Mehr als die genannte Länge kann nicht kommen: Dann reißt der Strom ab
        let load = async { Ok(self.engine.file(kind, id.clone(), rel, None).await?).and_then(|f| if f.length > most { Err(fail("app.errTooBigHere")) } else { Ok(f) }) };
        let key = l::peer_of(&id);
        let done = self.cache.get(key, &sign, &name, load).await;
        // Wurde die Kopplung währenddessen aufgehoben, kam das Aufräumen vielleicht zu früh für diese Datei
        if !self.engine.peers().iter().any(|p| p.key == key && p.status != l::PeerStatus::Removed) {
            self.cache.forget(key);
            return Err(fail("remote.errRefused"));
        }
        done
    }
    async fn upload(&self, project: String, name: &str, path: PathBuf, sent: Sent) -> Outcome<String> {
        let size = cache::source_size(&path)?;
        Ok(self.engine.upload(project, cache::safe_name(name), path, size, sent).await?)
    }
}

/* ---------------------------------------------------------------- Client */

#[derive(uniffi::Object)]
pub struct Client {
    core: Arc<Core>,
}

fn parse<T: for<'d> Deserialize<'d>>(v: Value) -> Outcome<T> {
    serde_json::from_value(v).map_err(|_| fail("remote.errFailed"))
}
/// Objekt ohne die Felder, die fehlen: Aus None würde sonst null
fn obj<const N: usize>(fields: [(&str, Option<Value>); N]) -> Value {
    Value::Object(fields.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect::<Map<_, _>>())
}
fn kind_of(k: FileKind) -> l::FileKind {
    match k {
        FileKind::Asset => l::FileKind::Asset,
        FileKind::Thumb => l::FileKind::Thumb,
        FileKind::Meeting => l::FileKind::Meeting,
    }
}
fn author(role: &str) -> Author {
    if role == "du" { Author::You } else { Author::Claude }
}
fn prompt_of(p: Option<String>) -> Option<Value> {
    p.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).map(Value::from)
}
fn owned<'a, A: 'a, B: From<&'a A>>(list: impl Iterator<Item = &'a Arc<A>>) -> Vec<B> {
    list.map(|x| B::from(&**x)).collect()
}

struct Sign(Arc<dyn Identity>);
impl l::Signer for Sign {
    fn public_key(&self) -> Result<Vec<u8>, l::KeyError> {
        self.0.public_key().map_err(|_| l::KeyError)
    }
    fn sign(&self, data: &[u8]) -> Result<Vec<u8>, l::KeyError> {
        self.0.sign(data.to_vec()).map_err(|_| l::KeyError)
    }
}

impl Client {
    fn state(&self) -> Arc<State> {
        self.core.engine.state()
    }
    /// Ein Aufruf drüben. Gibt die App ihn auf, bevor eine Leitung da ist, geht er nie hinaus. Ist er erst unterwegs, läuft er in der Leitung zu Ende
    async fn ask(&self, method: &'static str, args: Value) -> Outcome<Value> {
        let engine = self.core.engine.clone();
        Ok(while_wanted(async move { engine.call(method, args).await }).await?)
    }
    async fn tell(&self, method: &'static str, args: Value) -> Outcome<()> {
        self.ask(method, args).await.map(drop)
    }
    /// Eine ältere Werkbank wiese es nur ab, ohne zu sagen, warum
    fn knows_plans(&self, id: &str) -> Outcome<()> {
        let r = self.rights(id.into());
        if r.work && !r.plan { Err(say_with("plan.needsUpdate", &[("name", &r.pc)]).into()) } else { Ok(()) }
    }
}

#[uniffi::export]
impl Client {
    /// Lädt den letzten Stand vom Gerät, noch ohne Netz: Danach stehen alle Listen sofort da. `start` verbindet.
    /// Scheitert nur, wenn der Sicherheitsspeicher gerade nichts hergibt, etwa vor dem ersten Entsperren nach einem Neustart
    #[uniffi::constructor]
    pub fn new(options: Options, identity: Arc<dyn Identity>, vault: Arc<dyn Vault>, watcher: Arc<dyn Watcher>) -> Result<Arc<Self>, Fail> {
        let vault_key: [u8; 32] = vault.cache_key().ok().and_then(|k| k.try_into().ok()).ok_or_else(|| fail("app.errVault"))?;
        let ears = Arc::new(Ears::default());
        let hub = Hub::new(l::Options {
            dir: options.data_dir.into(),
            vault_key,
            device_name: options.device_name,
            signer: Arc::new(Sign(identity)),
            events: ears.clone(),
            runtime: rt().handle().clone(),
            tls: None,
            times: Default::default(),
            standard: Default::default(),
        })?;
        Ok(Arc::new(Client { core: Core::new(Arc::new(hub), &ears, watcher, Path::new(&options.cache_dir).join("dateien")) }))
    }
    /// Dieselbe Schnittstelle mit erfundenen Daten, ohne Netz. lang: „de“ oder „en“; cache_dir wie in `Options`.
    /// scene: „voll“ (oder leer) = verbunden mit drei PCs, eine Freigabe wartet, „leer“ = erster Start, „ziffern“ = mitten im Koppeln, „warten“ = hier bestätigt, drüben noch nicht, „offline“ = alles gerade weg,
    /// „ansehen“ = nur Ansehen erlaubt, „zustaende“ = jede Art von Verbindung, auch ein Proxy mit fehlendem Zugangscode, „viele“ = 60 Projekte, 3000 Sitzungen, 5000 Assets, langer Verlauf,
    /// „limit“ = Limit ausgeschöpft, zwei Sitzungen stehen, eine davon macht von selbst weiter, „alt“ = auf den PCs läuft eine Werkbank, die Zeitpläne, `set_go_on` und die Suche in Antworten noch nicht kennt.
    /// Zum Koppeln gilt jeder Link der Form https://…/koppeln#…; über proxy.example.org braucht er einen Zugangscode, einer, der mit „falsch“ beginnt, ist falsch, und bei „alte-app“ heißt es, diese Fassung sei zu alt
    #[uniffi::constructor]
    pub fn demo(lang: String, scene: String, cache_dir: String, watcher: Arc<dyn Watcher>) -> Arc<Self> {
        let ears = Arc::new(Ears::default());
        let demo = Demo::new(lang.starts_with("en"), &scene, ears.clone());
        Arc::new(Client { core: Core::new(demo, &ears, watcher, Path::new(&cache_dir).join("beispiel")) })
    }

    /* ------------------------------------------------------------ Leben */

    pub fn start(&self) {
        let _in = rt().enter();
        self.core.engine.start();
    }
    /// Endgültig: legt auf und sichert. Schreibt auf die Platte, also nicht vom Hauptthread rufen. Danach ein neues Objekt anlegen
    pub fn stop(&self) {
        self.core.local.close();
        self.core.engine.close();
    }
    /// true beim Zurückkehren: prüft die Leitungen und verbindet sofort neu. false legt sauber auf und sichert; iOS ruft es, bevor die Restzeit im
    /// Hintergrund abläuft, Android gar nicht, solange der Vordergrunddienst läuft. Schreibt dabei auf die Platte, also nicht vom Hauptthread rufen
    pub fn foreground(&self, on: bool) {
        let _in = rt().enter();
        let mut front = lock(&self.core.front);
        *front = on;
        if on {
            self.core.local.revive();
            self.core.engine.resume();
        } else {
            self.core.local.pause();
            self.core.engine.pause();
        }
    }
    /// Anderes Netz oder wieder Netz
    pub fn network_changed(&self) {
        let _in = rt().enter();
        self.core.engine.network_changed();
    }
    /// Für das gelegentliche Nachsehen im Hintergrund: verbindet, wartet auf den Stand aller erreichbaren PCs, höchstens so lange, legt wieder auf
    /// und liefert, was dich braucht. Auf einen PC, den der Proxy nicht kennt oder der aus ist, wartet es nicht.
    /// Ist die App vorne oder kommt sie inzwischen nach vorne (`foreground(true)`), legt es nicht auf
    pub async fn glance(&self, seconds: u32) -> Vec<Session> {
        let core = self.core.clone();
        while_wanted(async move {
            let until = Instant::now() + Duration::from_secs(seconds.clamp(1, 120).into());
            core.engine.resume();
            // Nicht am Status abzulesen: Der bleibt nach dem Aufwachen ein paar Sekunden auf „Verbunden“, damit die Oberfläche nicht flackert
            while !core.engine.settled() && Instant::now() < until {
                sleep(Duration::from_millis(100)).await;
            }
            let out = view::needs_you(&core.engine.state());
            let front = lock(&core.front);
            if !*front {
                core.engine.pause();
            }
            drop(front);
            out
        })
        .await
    }

    /* ------------------------------------------------------------ Stand */

    /// Alle, auch ausgeblendete, zuletzt Benutztes zuerst
    pub fn projects(&self) -> Vec<Project> {
        owned(self.state().projects.iter())
    }
    pub fn project(&self, id: String) -> Option<Project> {
        self.state().projects.iter().find(|p| p.id == id).map(|p| (&**p).into())
    }
    /// Alle Sitzungen, zuletzt Benutztes zuerst. Bei Tausenden kostet das Kopieren Zeit: Für die Tafel gibt es `board`, für ein Projekt `sessions_of`
    pub fn sessions(&self) -> Vec<Session> {
        owned(self.state().sessions.iter())
    }
    pub fn sessions_of(&self, project: String) -> Vec<Session> {
        owned(self.state().sessions.iter().filter(|s| s.project_id == project))
    }
    pub fn session(&self, id: String) -> Option<Session> {
        self.state().sessions.iter().find(|s| s.id == id).map(|s| (&**s).into())
    }
    /// Die Tafel, für alle Projekte oder eines. `limit` begrenzt nur „Alles andere“; wer weiter blättert, fragt mit mehr noch einmal
    pub fn board(&self, project: Option<String>, limit: u32) -> Board {
        view::board(&self.state(), project.as_deref(), limit as usize)
    }
    pub fn needs_you(&self) -> Vec<Session> {
        view::needs_you(&self.state())
    }
    pub fn assets(&self, project: String) -> Vec<Asset> {
        owned(self.state().assets.iter().filter(|x| x.project_id == project))
    }
    pub fn asset(&self, id: String) -> Option<Asset> {
        self.state().assets.iter().find(|x| x.id == id).map(|x| (&**x).into())
    }
    pub fn links(&self, project: String) -> Vec<WebLink> {
        owned(self.state().links.iter().filter(|x| x.project_id == project))
    }
    pub fn sites(&self, project: String) -> Vec<Site> {
        owned(self.state().sites.iter().filter(|x| x.project_id == project))
    }
    pub fn contacts(&self, project: String) -> Vec<Contact> {
        owned(self.state().contacts.iter().filter(|x| x.project_id == project))
    }
    pub fn meetings(&self, project: String) -> Vec<Meeting> {
        owned(self.state().meetings.iter().filter(|x| x.project_id == project))
    }
    pub fn apps(&self, project: String) -> Vec<RunningApp> {
        owned(self.state().apps.iter().filter(|x| x.project_id == project))
    }
    /// Web-Apps, die aus dieser Sitzung gestartet wurden: Sie enden mit ihr
    pub fn apps_of(&self, session: String) -> Vec<RunningApp> {
        owned(self.state().apps.iter().filter(|x| x.session_id.as_deref() == Some(&session)))
    }
    pub fn scripts(&self, project: String) -> Vec<Script> {
        owned(self.state().scripts.iter().filter(|x| x.project_id == project))
    }
    /// Zeitpläne des Projekts: was als Nächstes dran ist zuerst, Ausgeschaltetes hinten. Bleiben stehen, wenn der PC weg ist
    pub fn plans(&self, project: String) -> Vec<Plan> {
        owned(self.state().plans.iter().filter(|x| x.project_id == project))
    }
    pub fn plan(&self, id: String) -> Option<Plan> {
        self.state().plans.iter().find(|x| x.id == id).map(|x| (&**x).into())
    }
    /// Offene Terminals dieses Projekts, auch die von Sitzungen
    pub fn terms(&self, project: String) -> Vec<TermInfo> {
        let peers = self.core.engine.peers();
        let online = |id: &str| peers.iter().find(|p| p.key == l::peer_of(id) && p.status == l::PeerStatus::Connected);
        let mut out: Vec<TermInfo> = lock(&self.core.terms).values().filter(|t| t.project_id == project && !t.exited).filter_map(|t| online(&t.id).map(|p| TermInfo::new(t, p.os.into()))).collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }
    pub fn counts(&self, project: String) -> Counts {
        view::counts(&self.state(), &project)
    }
    /// Projekte und Sitzungen nach Titel, unscharf wie am Desktop, sofort und ohne Netz. Was man je geschrieben hat, findet `search`
    pub fn jump(&self, query: String, limit: u32) -> Found {
        view::jump(&self.state(), &query, limit as usize, now())
    }
    pub fn peers(&self) -> Vec<Peer> {
        self.core.engine.peers().into_iter().map(Peer::from).collect()
    }
    /// Limits der Claude-Konten aller PCs, die sie zeigen. Vorne steht das Konto, das seinem Limit am nächsten ist
    pub fn accounts(&self) -> Vec<ClaudeAccount> {
        usage::accounts(&self.state(), &self.core.engine.peers(), now())
    }
    /// Tokens zwischen je zwei Grenzen (Millisekunden seit 1970, aufsteigend, 2 bis 400). peer: ganze Kennung eines PCs; ohne zählen alle zusammen
    pub async fn usage(&self, peer: Option<String>, edges: Vec<i64>) -> Result<Usage, Fail> {
        let engine = self.core.engine.clone();
        while_wanted(async move { usage::usage(&*engine, peer.as_deref(), &edges).await }).await
    }
    /// Betriebssystem des PCs, von dem diese Kennung stammt, sofort und auch ohne Verbindung: Der Terminal-Baustein muss es wissen, bevor er zeichnet
    pub fn os_of(&self, id: String) -> Os {
        self.core.engine.peers().iter().find(|p| p.key == l::peer_of(&id)).map_or(Os::Windows, |p| p.os.into())
    }
    pub fn pairing(&self) -> Option<Pairing> {
        self.core.engine.pairing().map(Pairing::from)
    }
    pub fn device(&self) -> Device {
        let d = self.core.engine.device();
        Device { id: d.id, name: d.name }
    }
    /// id: Kennung von irgendetwas, das auf einem PC liegt
    pub fn rights(&self, id: String) -> Rights {
        view::rights(&self.state(), &self.core.engine.peers(), &id)
    }

    /* ------------------------------------------------------------ Koppeln und Verbindungen */

    /// Prüft Form und Proxy, ohne Netz. Der Link enthält ein Geheimnis: nie protokollieren
    pub fn check_link(&self, link: String) -> Result<LinkInfo, Fail> {
        let good = self.core.engine.check_link(link.trim());
        good.map(|i| LinkInfo { proxy_host: i.proxy, has_code: i.has_code }).map_err(|f| {
            // Ein fremder QR-Code ist kein kaputter Link
            if f.msg.key() == "remote.errLinkBroken" && !link.contains("/koppeln") && !link.starts_with("werkbank:") { fail("app.errForeignCode") } else { f.into() }
        })
    }
    /// Fertig, sobald die Ziffern in `pairing` stehen; alles Weitere hängt an zwei Menschen und kommt über den Watcher.
    /// Scheitert es am Zugangscode im Link, genügt `set_proxy_code` und derselbe Link noch einmal
    pub async fn join(&self, link: String) -> Result<(), Fail> {
        let core = self.core.clone();
        finish(async move {
            let link = link.trim();
            let (bare, code) = link.split_once('~').map_or((link, None), |(l, c)| (l, Some(c)));
            let host = core.engine.check_link(link)?.proxy;
            let code = code.filter(|c| !lock(&core.refused).as_ref().is_some_and(|r| r.replaced && r.host == host && r.code == *c));
            let done = core.engine.join(if code.is_some() { link } else { bare }.to_string()).await;
            if let (Some(c), Err(e)) = (code, &done)
                && e.msg.key() == "remote.relayCodeWrong"
            {
                *lock(&core.refused) = Some(Refused { host, code: c.into(), replaced: false });
            }
            Ok(done?)
        })
        .await
    }
    /// Antwort auf den Zahlenvergleich
    pub fn confirm(&self, same: bool) {
        let _in = rt().enter();
        self.core.engine.confirm(same);
    }
    pub fn cancel_pairing(&self) {
        let _in = rt().enter();
        self.core.engine.cancel_pairing();
    }
    /// Leer nimmt den eigenen Namen oder die Punktfarbe wieder weg
    pub fn update_peer(&self, id: String, name: Option<String>, color: Option<String>) {
        let _in = rt().enter();
        self.core.engine.update_peer(&id, name.as_deref(), color.as_deref());
    }
    /// Trennt für beide Seiten und löscht, was von dort auf dem Gerät liegt
    pub fn remove_peer(&self, id: String) {
        let _in = rt().enter();
        self.core.engine.remove_peer(&id);
        self.core.cache.forget(&id.chars().take(10).collect::<String>());
    }
    pub fn set_device_name(&self, name: String) -> Result<(), Fail> {
        let _in = rt().enter();
        Ok(self.core.engine.set_device_name(&name)?)
    }
    /// Zugangscode für diesen Proxy (`Peer.proxy` oder `LinkInfo.proxy_host`); leer entfernt ihn. Wird sicher abgelegt und ist nie wieder auszulesen.
    /// Meist unnötig: Der Einladungslink bringt ihn mit. Gebraucht wird er, wenn `Peer.proxy_locked` steht oder `join` am Code scheitert
    pub fn set_proxy_code(&self, proxy: String, code: String) -> Result<(), Fail> {
        let _in = rt().enter();
        self.core.engine.set_proxy_code(&proxy, code.trim())?;
        if let Some(r) = lock(&self.core.refused).as_mut().filter(|r| r.host == view::host_of(&proxy)) {
            r.replaced = !code.trim().is_empty();
        }
        Ok(())
    }

    /* ------------------------------------------------------------ Sitzungen */

    /// Weckt eine geparkte Sitzung, auf Wunsch gleich mit einer Nachricht. Liefert ihr Terminal
    pub async fn open_session(&self, session: String, prompt: Option<String>, cols: u16, rows: u16) -> Result<String, Fail> {
        let v = self.ask("openSession", json!([obj([("sessionId", Some(session.into())), ("prompt", prompt_of(prompt)), ("cols", Some(cols.into())), ("rows", Some(rows.into()))])])).await?;
        let Opened { pty_id, pasted, .. } = parse(v)?;
        // Eben hat sie ein anderes Gerät geweckt, und dort ist schon eine Frage offen: Die Nachricht steht nur in der Eingabe. Ohne Meldung hielte sie der Mensch für abgeschickt
        if pasted {
            let why = l::Msg::with("remote.errPasted", "name", self.core.pc_of(&pty_id));
            self.core.unsent(Unsent::prompt(&pty_id, String::new(), why, &self.core));
        }
        Ok(pty_id)
    }
    /// Beendet die Sitzung in ihrem fremden Terminal und öffnet sie in Werkbank. Vorher fragen: Was dort halb getippt ist, geht verloren
    pub async fn bring_here(&self, session: String, prompt: Option<String>, cols: u16, rows: u16) -> Result<String, Fail> {
        if self.end_external(vec![session.clone()]).await?.is_empty() {
            return Err(fail("dialogs.takeOverWorking"));
        }
        self.open_session(session, prompt, cols, rows).await
    }
    pub async fn new_session(&self, project: String, cwd: String, prompt: Option<String>, cols: u16, rows: u16) -> Result<NewSession, Fail> {
        let v = self.ask("newSession", json!([obj([("projectId", Some(project.into())), ("cwd", Some(cwd.into())), ("prompt", prompt_of(prompt)), ("cols", Some(cols.into())), ("rows", Some(rows.into()))])])).await?;
        parse::<Opened>(v).map(|x| NewSession { pty_id: x.pty_id, session_id: x.session_id })
    }
    /// Eine Eingabezeile am PC, auf Wunsch gleich mit einem Befehl
    pub async fn open_shell(&self, project: String, cwd: String, command: Option<String>, cols: u16, rows: u16) -> Result<String, Fail> {
        let v = self.ask("openShell", json!([obj([("projectId", Some(project.into())), ("cwd", Some(cwd.into())), ("command", command.map(Value::from)), ("cols", Some(cols.into())), ("rows", Some(rows.into()))])])).await?;
        parse::<Opened>(v).map(|x| x.pty_id)
    }
    pub async fn close_term(&self, pty: String) -> Result<(), Fail> {
        self.tell("closeTerm", json!([pty])).await
    }
    /// Liefert, wie viele geparkt wurden
    pub async fn park(&self, sessions: Vec<String>) -> Result<u32, Fail> {
        parse(self.ask("park", json!([sessions])).await?)
    }
    /// Beendet Sitzungen in fremden Terminals. Liefert die, bei denen es ging; wer gerade arbeitet, bleibt
    pub async fn end_external(&self, sessions: Vec<String>) -> Result<Vec<String>, Fail> {
        parse(self.ask("endExternal", json!([sessions])).await?)
    }
    /// Die letzten Nachrichten, mit `before` aus der vorigen Antwort die davor
    pub async fn history(&self, session: String, before: Option<u64>) -> Result<History, Fail> {
        let (engine, args) = (self.core.engine.clone(), before.map_or_else(|| json!([session]), |b| json!([session, b])));
        // Lange Verläufe zu zerlegen dauert: nicht auf dem Thread der App
        while_wanted(async move { Ok(parse::<WHistory>(engine.call("history", args).await?)?.into()) }).await
    }
    /// Der Verlauf eines Subagents, den `history` genannt hat: zuerst sein Auftrag (`by` = You), dann was er geantwortet hat
    pub async fn agent_history(&self, session: String, agent: String, before: Option<u64>) -> Result<History, Fail> {
        let (engine, args) = (self.core.engine.clone(), before.map_or_else(|| json!([session, agent]), |b| json!([session, agent, b])));
        while_wanted(async move { Ok(parse::<WHistory>(engine.call("agentHistory", args).await?)?.into()) }).await
    }
    /// Sucht auf allen verbundenen PCs in allem, was man je geschrieben hat
    pub async fn search(&self, query: String) -> Result<Vec<SearchHit>, Fail> {
        let engine = self.core.engine.clone();
        while_wanted(async move {
            let hits: Vec<WHit> = parse(engine.call("search", json!([query])).await?)?;
            Ok(hits.into_iter().map(|h| SearchHit { session_id: h.session_id, text: h.text, at: h.at as i64 }).collect())
        })
        .await
    }
    /// Sucht auf allen verbundenen PCs, die es können, in Claudes Antworten: höchstens 80 Stellen, das Jüngste zuerst, wörtlich Gefundenes weiter vorne. Unter zwei Zeichen kommt nichts,
    /// und wer nicht antwortet, fehlt einfach. Zu einer Stelle springt `history`, siehe `AnswerHit`
    pub async fn search_answers(&self, query: String) -> Result<Vec<AnswerHit>, Fail> {
        let Some(q) = answers::query(&query) else { return Ok(Vec::new()) };
        let engine = self.core.engine.clone();
        while_wanted(async move {
            let hits: Vec<WAnswer> = parse(engine.call("searchAnswers", json!([q])).await?)?;
            let state = engine.state();
            let known: HashSet<&str> = state.sessions.iter().map(|s| s.id.as_str()).collect();
            let hit = |h: WAnswer| AnswerHit { text: answers::bare(&h.text), session_id: h.session_id, at: h.at as i64, before: h.before as u64, exact: h.exact };
            Ok(hits.into_iter().filter(|h| known.contains(h.session_id.as_str())).map(hit).collect())
        })
        .await
    }
    /// Nach dem Limit von selbst weitermachen (`Session.limit`), nur mit `Rights.plan`. Steht sie gar nicht mehr, heißt es `plan.notStopped`
    pub async fn set_go_on(&self, session: String, on: bool) -> Result<(), Fail> {
        self.knows_plans(&session)?;
        self.tell("setGoOn", json!([session, on])).await
    }
    /// Nimmt „Braucht dich“ weg. Wer nur ansehen darf, hat dort keinen Hinweis, den er wegnehmen könnte: Dann geschieht nichts
    pub async fn seen(&self, session: String) -> Result<(), Fail> {
        if !self.rights(session.clone()).work {
            return Ok(());
        }
        self.tell("seen", json!([session])).await
    }
    pub async fn set_keep(&self, session: String, keep: bool) -> Result<(), Fail> {
        self.tell("setKeep", json!([session, keep])).await
    }
    /// Nur zwischen Projekten desselben PCs
    pub async fn move_session(&self, session: String, project: String) -> Result<(), Fail> {
        self.tell("moveSession", json!([session, project])).await
    }
    /// Aus der Liste nehmen; der Verlauf bleibt, `undo` holt sie zurück
    pub async fn hide_session(&self, session: String) -> Result<(), Fail> {
        self.tell("hideSession", json!([session])).await
    }
    /// Holt zurück, was mit dieser Kennung zuletzt entfernt wurde
    pub async fn undo(&self, id: String) -> Result<(), Fail> {
        self.tell("undo", json!([id])).await
    }

    /* ------------------------------------------------------------ Zeitpläne */

    /// Der Satz, was an der Eingabe noch fehlt, sofort und ohne Netz. Ob der Zeitpunkt schon vorbei ist, weiß nur der PC: Dann scheitern `save_plan` und `set_plan` mit `plan.past`
    pub fn plan_problem(&self, plan: PlanInput) -> Option<Phrase> {
        plan::problem(&plan)
    }
    /// Legt an oder ändert, nur mit `Rights.plan`. Liefert die Kennung
    pub async fn save_plan(&self, plan: PlanInput) -> Result<String, Fail> {
        if let Some(p) = plan::problem(&plan) {
            return Err(p.into());
        }
        self.knows_plans(&plan.project_id)?;
        parse::<WId>(self.ask("savePlan", plan::args(plan)).await?).map(|x| x.id)
    }
    pub async fn set_plan(&self, plan: String, on: bool) -> Result<(), Fail> {
        self.knows_plans(&plan)?;
        self.tell("setPlan", json!([plan, on])).await
    }
    /// `undo` holt ihn zurück
    pub async fn remove_plan(&self, plan: String) -> Result<(), Fail> {
        self.knows_plans(&plan)?;
        self.tell("removePlan", json!([plan])).await
    }

    /* ------------------------------------------------------------ Projekte */

    /// peer: ganze Kennung des PCs (`Peer.id`), root: Ordner dort. Liefert die Kennung des Projekts
    pub async fn create_project(&self, peer: String, name: String, root: String) -> Result<String, Fail> {
        let key: String = peer.chars().take(10).collect();
        parse(self.ask("createProject", json!([{ "name": name, "root": l::with_peer(&key, &root) }])).await?)
    }
    pub async fn update_project(&self, project: String, change: ProjectChange) -> Result<(), Fail> {
        let c = change;
        let what = obj([("name", c.name.map(Value::from)), ("dirs", c.dirs.map(Value::from)), ("hue", c.hue.map(Value::from)), ("pinned", c.pinned.map(Value::from)), ("hidden", c.hidden.map(Value::from))]);
        self.tell("updateProject", json!([project, what])).await
    }
    /// Ordner, in denen hier schon gearbeitet wurde, der Projektordner zuerst
    pub async fn cwds(&self, project: String) -> Result<Vec<String>, Fail> {
        parse(self.ask("cwds", json!([project])).await?)
    }
    /// Unterordner auf einem PC, von einem Projekt aus oder für ein neues (`peer`). dir leer = ganz oben beziehungsweise der Projektordner
    pub async fn folders(&self, project: Option<String>, peer: Option<String>, dir: String) -> Result<Folders, Fail> {
        let f: WFolders = parse(self.ask("folders", json!([obj([("projectId", project.map(Value::from)), ("peerId", peer.map(Value::from))]), dir])).await?)?;
        Ok(Folders { dir: f.dir, parent: f.parent, dirs: f.dirs })
    }

    /* ------------------------------------------------------------ Funde */

    /// Inhalt eines Textes, einer Tabelle, eines Markdown-Dokuments
    pub async fn asset_text(&self, asset: String) -> Result<String, Fail> {
        parse(self.ask("assetText", json!([asset])).await?)
    }
    /// Pfad des Assets, den der Agent dieser Sitzung lesen kann. Liegt es auf einem anderen PC, wandert eine Kopie hinüber; das kann dauern
    pub async fn asset_path(&self, asset: String, session: String) -> Result<String, Fail> {
        if l::peer_of(&asset) == l::peer_of(&session) {
            return parse(self.ask("assetFile", json!([asset, session])).await?);
        }
        let core = self.core.clone();
        while_wanted(async move {
            let project = core.engine.state().sessions.iter().find(|s| s.id == session).map(|s| s.project_id.clone()).ok_or_else(|| fail("remote.errRefused"))?;
            let copy = core.copy(l::FileKind::Asset, asset, None).await?;
            let name = copy.file_name().unwrap_or_default().to_string_lossy().into_owned();
            core.upload(project, &name, copy, Box::new(|_| {})).await
        })
        .await
    }
    pub async fn hide_asset(&self, asset: String) -> Result<(), Fail> {
        self.tell("hideAsset", json!([asset])).await
    }
    /// id leer = neu. url darf ohne https:// kommen
    pub async fn save_link(&self, project: String, id: Option<String>, url: String, title: String) -> Result<(), Fail> {
        self.tell("saveLink", json!([obj([("id", id.map(Value::from)), ("projectId", Some(project.into())), ("url", Some(url.trim().into())), ("title", Some(title.into()))])])).await
    }
    pub async fn pin_link(&self, link: String, pinned: bool) -> Result<(), Fail> {
        self.tell("pinLink", json!([link, pinned])).await
    }
    pub async fn remove_link(&self, link: String) -> Result<(), Fail> {
        self.tell("removeLink", json!([link])).await
    }
    /// password fehlt = bleibt, wie es ist; leer = entfernen
    pub async fn save_site(&self, project: String, id: Option<String>, name: String, url: String, password: Option<String>) -> Result<(), Fail> {
        self.tell("saveSite", json!([obj([("id", id.map(Value::from)), ("projectId", Some(project.into())), ("name", Some(name.into())), ("url", Some(url.trim().into())), ("password", password.map(Value::from))])])).await
    }
    pub async fn remove_site(&self, site: String) -> Result<(), Fail> {
        self.tell("removeSite", json!([site])).await
    }
    pub async fn site_password(&self, site: String) -> Result<String, Fail> {
        parse(self.ask("sitePassword", json!([site])).await?)
    }
    /// id leer = neu
    pub async fn save_contact(&self, contact: Contact) -> Result<(), Fail> {
        let c = contact;
        self.tell("saveContact", json!([{ "id": c.id, "projectId": c.project_id, "name": c.name, "role": c.role, "company": c.company, "email": c.email, "phone": c.phone, "note": c.note }])).await
    }
    pub async fn remove_contact(&self, contact: String) -> Result<(), Fail> {
        self.tell("removeContact", json!([contact])).await
    }
    /// Gesprochenes als Markdown
    pub async fn meeting_text(&self, meeting: String) -> Result<String, Fail> {
        parse(self.ask("meetingText", json!([meeting])).await?)
    }
    /// Schreibt das Protokoll am PC und liefert seinen Pfad dort, zum Mitgeben an einen Agent
    pub async fn meeting_protocol(&self, meeting: String) -> Result<String, Fail> {
        parse(self.ask("meetingProtocol", json!([meeting])).await?)
    }
    /// Liefert die neue Kennung: Sie hängt am Ordner
    pub async fn rename_meeting(&self, meeting: String, name: String) -> Result<String, Fail> {
        parse::<WId>(self.ask("renameMeeting", json!([meeting, name])).await?).map(|x| x.id)
    }
    /// Legt die Aufnahme am PC in den Papierkorb. false = ging nicht, etwa weil sie dort noch offen ist
    pub async fn remove_meeting(&self, meeting: String) -> Result<bool, Fail> {
        parse(self.ask("removeMeeting", json!([meeting])).await?)
    }

    /* ------------------------------------------------------------ Terminal */

    /// Welche Terminals zu sehen sind und welche Sitzung den Blick hat (leer = keine): Sie gilt am PC als gesehen. Angehängte Terminals zählen von selbst dazu
    pub fn viewing(&self, ptys: Vec<String>, session: String) {
        let _in = rt().enter();
        self.core.eyes.viewing(ptys, session);
    }
    /// Zeigt ein Terminal, solange das Ergebnis lebt, auch über Abrisse hinweg. resume = der Bildschirm steht noch so da wie beim letzten Abhängen
    /// (höchstens eine Minute her): Dann kommt nur Neues statt `reset` und alles. Je Terminal genügt eine Senke
    pub fn attach(&self, pty: String, sink: Arc<dyn TermSink>, resume: bool) -> Arc<Term> {
        let _in = rt().enter();
        Term::open(pty, resume, sink, &self.core)
    }

    /* ------------------------------------------------------------ Dateien */

    /// Holt eine Datei und liefert den Pfad ihrer Kopie auf diesem Gerät. rel nur bei Meetings
    pub async fn file(&self, kind: FileKind, id: String, rel: Option<String>) -> Result<String, Fail> {
        let core = self.core.clone();
        while_wanted(async move { core.copy(kind_of(kind), id, rel).await.map(|p| p.to_string_lossy().into_owned()) }).await
    }
    /// Adresse auf 127.0.0.1 für Player und Webansicht, mit Range: Videos laufen, ohne ganz geladen zu sein. HTML bekommt Regeln mit, die jedes Netz verbieten.
    /// Gilt bis `stop`. Nach `foreground(true)` neu fragen, wenn der Player nichts mehr bekommt: Hat inzwischen eine andere App den Port, gelten alte Adressen nicht mehr
    pub fn media_url(&self, kind: FileKind, id: String, rel: Option<String>) -> String {
        let _in = rt().enter();
        let state = self.state();
        let html = kind == FileKind::Asset && state.assets.iter().any(|a| a.id == id && a.kind == l::AssetKind::Html);
        let name = rel.clone().or_else(|| state.assets.iter().find(|a| a.id == id).map(|a| a.name.clone())).unwrap_or_default();
        self.core.local.media_url(kind_of(kind), id, rel, &name, html)
    }
    /// Legt eine Datei dieses Geräts ins Projekt und liefert ihren Pfad am PC. Bilder vorher in JPEG oder PNG wandeln: HEIC liest Claude nicht
    pub async fn upload(&self, project: String, name: String, path: String, progress: Option<Arc<dyn UploadProgress>>) -> Result<String, Fail> {
        let core = self.core.clone();
        while_wanted(async move {
            let (path, stop) = (PathBuf::from(path), Arc::new(tokio::sync::Notify::new()));
            let (total, enough) = (cache::source_size(&path)?, stop.clone());
            let mut last = None::<Instant>;
            let sent: Sent = Box::new(move |n| {
                let due = last.is_none_or(|t| t.elapsed() > Duration::from_millis(100)) || n == total;
                if let Some(p) = progress.as_ref().filter(|_| due) {
                    last = Some(Instant::now());
                    if !tokio::task::block_in_place(|| p.progress(n, total)) {
                        enough.notify_one();
                    }
                }
            });
            tokio::select! {
                done = core.upload(project, &name, path, sent) => done,
                () = stop.notified() => Err(fail("app.uploadCancelled")),
            }
        })
        .await
    }
    /// So viel belegen Kopien auf dem Gerät
    pub fn cache_size(&self) -> u64 {
        self.core.cache.size()
    }
    pub fn clear_cache(&self) {
        self.core.cache.clear();
    }

    /* ------------------------------------------------------------ Web-Apps */

    /// Adresse, unter der eine laufende Web-App des Projekts hier erreichbar ist. Andere Adressen kommen unverändert zurück.
    /// Der Port bleibt offen bis `close_urls`; andere Apps auf dem Gerät erreichten ihn auch, darum nur, solange die Seite zu sehen ist
    pub async fn local_url(&self, project: String, url: String) -> Result<String, Fail> {
        let (core, rights) = (self.core.clone(), self.rights(project.clone()));
        while_wanted(async move { core.local.app_url(&project, &url, &rights).await }).await
    }
    pub fn close_urls(&self) {
        self.core.local.close_apps();
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opened {
    pty_id: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    pasted: bool,
}
#[derive(Deserialize)]
struct WTurn {
    role: String,
    text: String,
    at: f64,
    #[serde(default)]
    tools: u32,
    #[serde(default)]
    images: u32,
    #[serde(default)]
    agents: Vec<WAgent>,
    #[serde(default)]
    assets: Vec<String>,
}
#[derive(Deserialize)]
struct WAgent {
    id: String,
    title: String,
    #[serde(rename = "type")]
    kind: String,
    model: String,
    at: f64,
    until: f64,
    state: String,
    steps: u32,
}
#[derive(Deserialize)]
struct WNow {
    at: f64,
    tools: u32,
    agents: Vec<WAgent>,
}
#[derive(Deserialize)]
struct WHistory {
    turns: Vec<WTurn>,
    before: f64,
    #[serde(default)]
    now: Option<WNow>,
}
impl From<WAgent> for AgentRun {
    fn from(a: WAgent) -> Self {
        let status = match a.state.as_str() {
            "laeuft" => AgentStatus::Running,
            "abgebrochen" => AgentStatus::Stopped,
            _ => AgentStatus::Done,
        };
        let title = if a.title.is_empty() { a.kind.clone() } else { a.title };
        let model = if a.model.is_empty() { String::new() } else { crate::usage::model_name(&a.model) };
        AgentRun { id: a.id, title, kind: a.kind, model, at: a.at as i64, until: a.until as i64, status, steps: a.steps }
    }
}
impl From<WHistory> for History {
    fn from(h: WHistory) -> Self {
        let all = |l: Vec<WAgent>| l.into_iter().map(AgentRun::from).collect::<Vec<_>>();
        let turn = |t: WTurn| Turn { by: author(&t.role), text: t.text, at: t.at as i64, tools: t.tools, images: t.images, agents: all(t.agents), assets: t.assets };
        History { turns: h.turns.into_iter().map(turn).collect(), before: h.before as u64, now: h.now.map(|n| Meanwhile { at: n.at as i64, tools: n.tools, agents: all(n.agents) }) }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WHit {
    session_id: String,
    text: String,
    at: f64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WAnswer {
    session_id: String,
    text: String,
    at: f64,
    before: f64,
    #[serde(default)]
    exact: bool,
}
#[derive(Deserialize)]
struct WFolders {
    dir: String,
    parent: String,
    dirs: Vec<String>,
}
#[derive(Deserialize)]
struct WId {
    id: String,
}

#[cfg(test)]
#[path = "angriff.rs"]
mod angriff;
