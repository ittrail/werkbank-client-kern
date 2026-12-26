//! Die Schnittstelle der Apps gegen den echten Proxy und eine echte Werkbank aus TypeScript, alles auf 127.0.0.1. Vorher: `node pruefung/bauen.mjs`.
//! Gerufen wird genau das, was Swift und Kotlin rufen. Die Zugangscodes hier sind erfunden.
// Der Kern nennt die Leitung kurz, das Werkzeug aus pruefung/ mit vollem Namen
extern crate leitung as werkbank_leitung;
#[path = "../../pruefung/tests/gemeinsam/mod.rs"]
mod gemeinsam;
use gemeinsam::{Other, folder, until, wait};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use werkbank_kern::*;
use werkbank_leitung::{Signer, SoftKey};

/// Zählt jedes Byte, das dieser Prozess gerade belegt. Was das System anzeigt, schwankt um Dutzende MB: Ausgelagertes zählt dort nicht mit, Freigegebenes noch lange
struct Counting;
static LIVE: AtomicIsize = AtomicIsize::new(0);
static BLOCKS: AtomicIsize = AtomicIsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as isize, Relaxed);
        BLOCKS.fetch_add(1, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Relaxed);
        BLOCKS.fetch_sub(1, Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

const CODE: &str = "Werkstatt-7319!";
const NEW: &str = "Neues=Schloss_42#";

/* ---------------------------------------------------------------- Ein Handy */

/// Sicherheitsspeicher, der sich sperren lässt
struct Safe {
    key: SoftKey,
    locked: AtomicBool,
}
impl Identity for Safe {
    fn public_key(&self) -> Result<Vec<u8>, KeyError> {
        Signer::public_key(&self.key).map_err(|_| KeyError::Lost)
    }
    fn sign(&self, data: Vec<u8>) -> Result<Vec<u8>, KeyError> {
        Signer::sign(&self.key, &data).map_err(|_| KeyError::Lost)
    }
}
impl Vault for Safe {
    fn cache_key(&self) -> Result<Vec<u8>, KeyError> {
        if self.locked.load(Relaxed) { Err(KeyError::Locked) } else { Ok(vec![7; 32]) }
    }
}
#[derive(Default)]
struct Watch {
    calls: AtomicUsize,
    parts: Mutex<Vec<Part>>,
    said: Mutex<Vec<String>>,
    unsent: Mutex<Vec<Arc<Unsent>>>,
}
impl Watcher for Watch {
    fn changed(&self, parts: Vec<Part>) {
        self.calls.fetch_add(1, Relaxed);
        self.parts.lock().unwrap().extend(parts);
    }
    fn message(&self, _kind: MessageKind, phrase: Phrase) {
        self.said.lock().unwrap().push(phrase.key);
    }
    fn unsent(&self, lost: Arc<Unsent>) {
        self.unsent.lock().unwrap().push(lost);
    }
}
struct App {
    c: Arc<Client>,
    watch: Arc<Watch>,
    safe: Arc<Safe>,
    dir: PathBuf,
}
impl App {
    fn new() -> Self {
        let a = Self::open(folder(), Arc::new(Safe { key: SoftKey::new(Duration::from_millis(60)), locked: AtomicBool::new(false) })).unwrap();
        a.c.start();
        a
    }
    /// Noch ohne Netz, wie beim Start der App
    fn open(dir: PathBuf, safe: Arc<Safe>) -> Result<Self, Fail> {
        let watch = Arc::new(Watch::default());
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let options = Options { data_dir: at("daten"), cache_dir: at("zwischen"), device_name: "Handy".into(), version: "1.0.0".into() };
        Ok(App { c: Client::new(options, safe.clone(), safe.clone(), watch.clone())?, watch, safe, dir })
    }
    /// Beendet die App; neu gestartet wird sie mit `open` und `start`
    fn quit(self) -> (PathBuf, Arc<Safe>) {
        self.c.stop();
        (self.dir.clone(), self.safe.clone())
    }
    fn restart(self) -> Self {
        let (dir, safe) = self.quit();
        let a = Self::open(dir, safe).unwrap();
        a.c.start();
        a
    }
    /// Link öffnen, Ziffern auf beiden Seiten vergleichen und bestätigen
    async fn pair(&self, other: &Other, pc: &str, link: &str) {
        let had = self.c.peers().len();
        ok(self.c.join(link.into()).await);
        let p = self.c.pairing().unwrap();
        assert_eq!((p.step, p.code.len()), (PairStep::Compare, 6));
        until("Ziffern drüben", async || other.js(format!("return w.{pc}.hub.state().pairing?.code ?? ''")).await == p.code.as_str()).await;
        self.c.confirm(true);
        other.js(format!("w.{pc}.hub.confirm(true)")).await;
        until("gekoppelt", async || self.c.pairing().is_none() && self.c.peers().len() > had).await;
        self.connected().await;
    }
    async fn connected(&self) {
        until("verbunden", async || !self.c.peers().is_empty() && self.c.peers().iter().all(|p| p.status == PeerStatus::Connected)).await;
    }
    fn locked(&self) -> Option<String> {
        let p = &self.c.peers()[0];
        p.proxy_locked.then(|| p.proxy_error.as_ref().map_or_else(String::new, |x| x.key.clone()))
    }
    fn saw(&self, part: Part) -> bool {
        self.watch.parts.lock().unwrap().contains(&part)
    }
}
async fn invite(other: &Other, pc: &str, share: &str) -> String {
    other.js(format!("const r = await w.{pc}.hub.invite({share}); if (!r.ok) throw new Error(JSON.stringify(r.error)); return r.link")).await.as_str().unwrap().to_owned()
}
#[track_caller]
fn ok<T>(r: Result<T, Fail>) -> T {
    r.unwrap_or_else(|Fail::Failed { phrase }| panic!("{phrase:?}"))
}
#[track_caller]
fn key<T>(r: Result<T, Fail>) -> String {
    match r {
        Ok(_) => panic!("hätte scheitern müssen"),
        Err(Fail::Failed { phrase }) => phrase.key,
    }
}

#[derive(Default)]
struct Screen {
    text: Mutex<String>,
    resets: AtomicUsize,
    /// Reihenfolge der Rufe: R = reset, W = resumed, D = data (mehrere hintereinander einmal), C = caught_up, A = away
    order: Mutex<String>,
    size: Mutex<Option<(u16, u16, bool)>>,
    end: Mutex<Option<i32>>,
}
impl TermSink for Screen {
    fn reset(&self) {
        self.resets.fetch_add(1, Relaxed);
        self.note('R');
        self.text.lock().unwrap().clear();
    }
    fn resumed(&self) {
        self.note('W');
    }
    fn caught_up(&self) {
        self.note('C');
    }
    fn data(&self, bytes: Vec<u8>) {
        self.note('D');
        self.text.lock().unwrap().push_str(std::str::from_utf8(&bytes).expect("nie mitten im Zeichen"));
    }
    fn size(&self, cols: u16, rows: u16, mine: bool, _by: String) {
        *self.size.lock().unwrap() = Some((cols, rows, mine));
    }
    fn ended(&self, code: i32) {
        *self.end.lock().unwrap() = Some(code);
    }
    fn away(&self) {
        self.note('A');
    }
}
impl Screen {
    fn note(&self, c: char) {
        let mut o = self.order.lock().unwrap();
        if c != 'D' || !o.ends_with('D') {
            o.push(c);
        }
    }
    fn order(&self) -> String {
        self.order.lock().unwrap().clone()
    }
    fn has(&self, s: &str) -> bool {
        self.text.lock().unwrap().contains(s)
    }
}
struct Bar {
    seen: AtomicU64,
    stop: bool,
}
impl UploadProgress for Bar {
    fn progress(&self, sent: u64, _total: u64) -> bool {
        self.seen.store(sent, Relaxed);
        !self.stop
    }
}
/// Eine kleine Web-App „drüben“; sie nennt den Host, der sie erreicht hat
async fn web_app() -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let (mut all, mut b) = (Vec::new(), [0; 2048]);
                while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b).await {
                        Ok(n) if n > 0 => all.extend(&b[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&all).to_lowercase();
                let host = head.lines().find_map(|l| l.strip_prefix("host: ")).unwrap_or("").to_owned();
                let body = format!("Web-App für {host}");
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}
/// GET auf eine Adresse des Kerns; liefert Kopf und Inhalt
async fn get(url: &str, extra: &str) -> (String, Vec<u8>) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut s = tokio::net::TcpStream::connect(host).await.unwrap();
    s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{extra}\r\n").as_bytes()).await.unwrap();
    let mut all = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut all)).await.expect("Antwort");
    let cut = all.windows(4).position(|w| w == b"\r\n\r\n").map_or(all.len(), |i| i + 4);
    let body = all.split_off(cut);
    (String::from_utf8_lossy(&all).into_owned(), body)
}

/// Schickt, was dasteht, und liest, bis die andere Seite schließt oder `end` kommt
async fn raw(s: &mut tokio::net::TcpStream, send: &[u8], end: &str) -> String {
    let (mut from, mut to) = s.split();
    let mut all = Vec::new();
    let read = async {
        let mut b = [0; 4096];
        while let Ok(n) = from.read(&mut b).await {
            all.extend(&b[..n]);
            if n == 0 || (!end.is_empty() && all.ends_with(end.as_bytes())) {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(async { to.write_all(send).await }, read) }).await.expect("Ende der Antwort");
    String::from_utf8_lossy(&all).into_owned()
}
/// Nennt drüben diesen Port als laufende Web-App des Projekts und holt die Adresse hier
async fn local(other: &Other, app: &App, port: u16) -> String {
    other.js(format!("w.a.set({{ apps: [{{ id: 'app', projectId: 'c:\\\\projects\\\\laden', port: {port}, url: 'http://localhost:{port}', title: 'Laden', process: 'node', pid: 1 }}] }})")).await;
    let laden = app.c.projects().iter().find(|p| p.name == "laden").unwrap().id.clone();
    until("Web-App gemeldet", async || app.c.apps(laden.clone()).iter().any(|a| a.port == port)).await;
    ok(app.c.local_url(laden, format!("http://localhost:{port}/")).await)
}

const SHOP: &str = "w.a.set({ projects: [w.project('laden'), w.project('lager', { lastActivity: 5 })], sessions: [
  w.session('s1', 'laden', { ptyId: 't1', live: { pid: 1, status: 'waiting', waitingFor: 'permission', where: 'hier', startedAt: 1, statusAt: 5 }, attention: { reason: 'waiting', at: 5 } }),
  w.session('s2', 'laden', { lastActivity: 900 }), w.session('s3', 'lager', { live: { pid: 2, status: 'busy', where: 'hier', startedAt: 1, statusAt: 5 } })] });
  w.a.term('t1', 'laden', 's1'); w.a.print('t1', 'Darf ich? 🙂 ');";

/// Stand am PC, in dem s1 auf eine Freigabe wartet oder nicht. Mit w.a.set erfährt es auch das Handy, mit w.a.st = … nur der PC
const S1: &str = "const s1 = (asks) => ({ ...w.a.st, sessions: w.a.st.sessions.map((s) => s.id === 's1' ? { ...s, live: { ...s.live, status: asks ? 'waiting' : 'idle', waitingFor: asks ? 'permission' : undefined }, attention: asks ? { reason: 'waiting', at: 5 } : undefined } : s) });";

/* ---------------------------------------------------------------- Prüfungen */

/// Offener Proxy: koppeln, Tafel, Terminal, Verlauf, Dateien, Medien, Web-App, Hochladen
#[tokio::test(flavor = "multi_thread")]
async fn ohne_code_ein_ganzer_arbeitstag() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); {SHOP}")).await;
    let link = invite(&other, "a", "w.ALL").await;
    assert!(!ok(app.c.check_link(link.clone())).has_code);
    assert_eq!(key(app.c.check_link("https://example.org/speisekarte".into())), "app.errForeignCode");
    app.pair(&other, "a", &link).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    // Der Rückruf kommt gebündelt, also etwas nach dem Stand
    until("alles gemeldet", async || app.saw(Part::Sessions) && app.saw(Part::Peers) && app.saw(Part::Pairing)).await;
    let peer = &app.c.peers()[0];
    assert_eq!((peer.name.as_str(), peer.version.as_str(), peer.proxy_locked), ("Büro-PC", "1.1.0", false));
    assert_eq!(peer.granted, Some(Granted { projects: Shared::All, level: Level::Work }));

    let board = app.c.board(None, 10);
    assert_eq!((board.needs.len(), board.working.len(), board.rest.len(), board.more), (1, 1, 1, 0));
    let s1 = board.needs[0].clone();
    assert_eq!((s1.state, s1.id.starts_with('@')), (SessionState::WaitingPermission, true));
    let laden = s1.project_id.clone();
    assert_eq!((app.c.projects()[0].id.clone(), app.c.counts(laden.clone()).sessions), (laden.clone(), 2));
    assert_eq!(app.c.jump("lag".into(), 5).projects[0].name, "lager");
    let r = app.c.rights(s1.id.clone());
    assert_eq!((r.online, r.work, r.pc.as_str(), r.why), (true, true, "Büro-PC", None));
    until("offene Terminals", async || app.c.terms(laden.clone()).len() == 1).await;

    // Terminal: Größe, Einfügen ohne Steuerzeichen, geteiltes Zeichen, Reihenfolge
    let screen = Arc::new(Screen::default());
    let pty = s1.pty_id.clone().unwrap();
    let term = app.c.attach(pty.clone(), screen.clone(), false);
    until("Frage im Terminal", async || screen.has("Darf ich? 🙂")).await;
    until("Ende des Verlaufs", async || screen.order() == "RDC").await;
    term.resize(60, 20);
    term.write(b"1".to_vec());
    let smile = "🙂".as_bytes();
    term.write(smile[..2].to_vec());
    term.write(smile[2..].to_vec());
    until("Eingaben drüben", async || other.js("return w.a.ptys.get('t1').typed").await == "1🙂").await;
    other.js(format!("{S1} w.a.set(s1(false))")).await;
    until("Frage beantwortet", async || app.c.session(s1.id.clone()).is_some_and(|s| s.state == SessionState::Ready)).await;
    term.send_prompt("Ja,\nbitte\x1b[201~\x03 weiter\u{9b}!  ".into());
    let want = "1🙂\x1b[200~Ja,\nbitte[201~ weiter!\x1b[201~\r";
    until("Auftrag drüben", async || other.js("return w.a.ptys.get('t1').typed").await == want).await;
    until("Größe richtet sich nach dem Handy", async || *screen.size.lock().unwrap() == Some((60, 20, true))).await;
    assert_eq!(other.js("return w.a.ptys.get('t1').size").await, serde_json::json!([60, 20]));
    // Abriss: Das Terminal läuft weiter, ohne dass die App etwas tut
    other.js("w.r.cut(); w.a.print('t1', 'nach dem Abriss')").await;
    until("Terminal ist wieder da", async || screen.has("nach dem Abriss")).await;
    // Es ging ohne Neuanfang weiter, und die App erfuhr vor dem Verpassten davon
    until("Verpasstes ist nachgereicht", async || screen.order().ends_with("WDC")).await;
    assert_eq!(screen.resets.load(Relaxed), 1);
    // Zweimal angehängt, etwa Vollbild über der Sitzung: Das neue zeigt alles, das Loslassen des alten stört es nicht
    let second = Arc::new(Screen::default());
    let again = app.c.attach(pty.clone(), second.clone(), false);
    until("zweites Bild", async || second.has("nach dem Abriss")).await;
    term.detach();
    other.js("w.a.print('t1', 'nur noch eines')").await;
    until("zweites lebt", async || second.has("nur noch eines")).await;
    assert!(!screen.has("nur noch eines"));
    other.js("w.a.exit('t1', 3)").await;
    until("Ende gemeldet", async || *second.end.lock().unwrap() == Some(3)).await;
    drop(again);
    until("Terminal ist aus der Liste", async || app.c.terms(laden.clone()).is_empty()).await;

    // Aufrufe und ihre Sätze
    let h = ok(app.c.history(s1.id.clone(), None).await);
    assert_eq!((h.turns[0].by, h.turns[0].text.as_str(), h.before), (Author::You, "Frage 🙂", 0));
    let hit = &ok(app.c.search("wort".into()).await)[0];
    assert_eq!((hit.text.as_str(), hit.session_id.starts_with('@')), ("wort auf Büro-PC", true));
    let s2 = app.c.sessions_of(laden.clone()).into_iter().find(|s| s.title == "s2").unwrap();
    assert!(ok(app.c.open_session(s2.id.clone(), Some("Los".into()), 60, 20).await).starts_with('@'));
    match app.c.new_session(laden.clone(), "C:\\weg".into(), None, 60, 20).await {
        Err(Fail::Failed { phrase }) => assert_eq!((phrase.key.as_str(), phrase.params["dir"].as_str()), ("main.folderGone", "C:\\weg")),
        Ok(_) => panic!("hätte scheitern müssen"),
    }
    assert_eq!(ok(app.c.park(vec![s2.id.clone()]).await), 1);

    // Verbrauch: Konto des PCs, Summen über alle Abschnitte, Namen zum Anzeigen
    other.js("w.konto = (at, used) => ({ id: 'ab'.repeat(8), name: '', plan: 'Max', on: [''], limits: [{ kind: 'seven_day', used, resets: Date.now() + 9e6, at }] }); w.a.set({ accounts: [w.konto(5, 61.5)] })").await;
    until("Konto gemeldet", async || app.saw(Part::Usage) && !app.c.accounts().is_empty()).await;
    let a = &app.c.accounts()[0];
    assert_eq!((a.used, &*a.plan, &a.pcs[..], a.limits.len(), a.limits[0].kind), (61.5, "Max", &["Büro-PC".to_owned()][..], 1, LimitKind::Week));
    let u = ok(app.c.usage(None, vec![1000, 2000, 3000, 4000]).await);
    assert_eq!((u.since, u.ready, u.bars.iter().map(|b| b.output).collect::<Vec<_>>(), u.sum.output, u.sum.cache_write), (1_704_067_200_000, 0.5, vec![1, 2, 3], 6, 12));
    assert_eq!((u.projects.len(), &*u.projects[2].id, u.projects[2].sum.output, &*u.models[0].name, u.notes.len()), (3, "", 2, "Opus 5.6", 0));
    assert!(u.sessions.iter().any(|s| s.name == "s1" && s.id == s1.id && s.project_id == laden));
    assert_eq!(ok(app.c.usage(Some("x".into()), vec![1, 2]).await).sum, Tokens::default(), "unbekannter PC");
    assert!(app.c.usage(None, vec![1]).await.is_err() && app.c.usage(None, vec![2, 1]).await.is_err());

    // Zeitpläne, Weitermachen nach dem Limit, Suche in Antworten. Eine Werkbank, die das nicht kennt, bekommt gar nichts davon
    let input = PlanInput { id: None, project_id: laden.clone(), title: String::new(), prompt: "Bestand zählen".into(), time: "07:30".into(), repeat: Repeat::Weekly, days: vec![5, 1], date: String::new(), on: true };
    assert_eq!(app.c.plan_problem(PlanInput { days: vec![], ..input.clone() }).unwrap().key, "plan.noDays");
    if other.js("return w.plans").await == true {
        assert!(app.c.rights(laden.clone()).plan && app.c.plans(laden.clone()).is_empty());
        let id = ok(app.c.save_plan(input.clone()).await);
        until("Plan ist da", async || app.saw(Part::Plans) && app.c.counts(laden.clone()).plans == 1).await;
        let p = app.c.plan(id.clone()).unwrap();
        assert_eq!((p.project_id == laden, &*p.prompt, p.repeat, &p.days[..], p.next), (true, "Bestand zählen", Repeat::Weekly, &[1, 5][..], None));
        assert_eq!(ok(app.c.save_plan(PlanInput { id: Some(id.clone()), title: "Bestand".into(), ..input.clone() }).await), id);
        until("Plan ist geändert", async || app.c.plan(id.clone()).unwrap().title == "Bestand").await;
        assert_eq!(key(app.c.set_plan(id.clone(), true).await), "plan.past");
        ok(app.c.remove_plan(id).await);
        assert_eq!(key(app.c.set_go_on(s2.id.clone(), true).await), "plan.notStopped");
        let state = || app.c.session(s2.id.clone()).unwrap().state;
        other.js("w.halt = (ms) => w.a.set({ sessions: w.a.st.sessions.map((s) => s.id === 's2' ? { ...s, limit: ms ? { kind: 'five_hour', resets: Date.now() + ms, at: 5 } : undefined } : s) }); w.halt(9e6)").await;
        until("steht am Limit", async || state() == SessionState::AtLimit).await;
        ok(app.c.set_go_on(s2.id.clone(), true).await);
        until("macht weiter", async || state() == SessionState::GoesOn).await;
        ok(app.c.set_go_on(s2.id.clone(), false).await);
        until("macht nicht weiter", async || state() == SessionState::AtLimit).await;
        // Läuft es ab, sagt der PC nichts. Die App erfährt es trotzdem
        let resets = || app.c.session(s2.id.clone()).unwrap().limit.unwrap().resets;
        let was = resets();
        other.js("w.halt(1500)").await;
        until("neue Frist", async || resets() < was).await;
        app.watch.parts.lock().unwrap().clear();
        until("Limit beginnt neu", async || app.saw(Part::Sessions) && state() == SessionState::LimitOver).await;
        other.js("w.halt(0)").await;
        until("läuft wieder", async || app.c.session(s2.id.clone()).unwrap().limit.is_none()).await;
        let hits = ok(app.c.search_answers(" zwei  Wörter ".into()).await);
        assert_eq!((hits.len(), &*hits[0].text, hits[0].before, hits[0].session_id.starts_with('@')), (1, "… zwei Wörter auf Büro-PC", 7, true), "{hits:?}");
    } else {
        assert!(app.c.rights(laden.clone()).work && !app.c.rights(laden.clone()).plan);
        assert_eq!((key(app.c.save_plan(input).await), key(app.c.set_go_on(s2.id.clone(), true).await)), ("plan.needsUpdate".into(), "plan.needsUpdate".into()));
        assert!(ok(app.c.search_answers("wort".into()).await).is_empty());
    }

    // Dateien: Kopie, Stücke mit Range, falscher Zufallswert
    other.js("w.big = w.Buffer.alloc(3_000_000, 'Werkbank!'); w.a.asset('a1', 'laden', 'Plan.pdf', w.big, { type: 'application/pdf', kind: 'pdf' }); w.a.asset('v1', 'laden', 'Film.mp4', w.big, { type: 'video/mp4', kind: 'video' })").await;
    until("Assets da", async || app.c.assets(laden.clone()).len() == 2).await;
    until("Funde gemeldet", async || app.saw(Part::Finds)).await;
    let list = app.c.assets(laden.clone());
    let (pdf, film) = (list.iter().find(|a| a.name == "Plan.pdf").unwrap().clone(), list.iter().find(|a| a.name == "Film.mp4").unwrap().clone());
    let path = ok(app.c.file(FileKind::Asset, pdf.id.clone(), None).await);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!((path.ends_with("Plan.pdf"), bytes.len(), &bytes[..18]), (true, 3_000_000, &b"Werkbank!Werkbank!"[..]));
    other.js("w.a.files.delete('a1')").await;
    assert_eq!(ok(app.c.file(FileKind::Asset, pdf.id.clone(), None).await), path, "beim zweiten Mal vom Gerät");
    assert!(app.c.cache_size() >= 3_000_000);
    let url = app.c.media_url(FileKind::Asset, film.id.clone(), None);
    let (head, part) = get(&url, "Range: bytes=9-17\r\n").await;
    assert!(head.starts_with("HTTP/1.1 206") && head.to_lowercase().contains("content-range: bytes 9-17/3000000"), "{head}");
    assert_eq!(part, b"Werkbank!");
    assert_eq!(get(&url, "").await.1.len(), 3_000_000);
    assert!(!get(&url.replace("Film", "Anderes"), "").await.0.is_empty());

    // Web-App durch den Tunnel: Die Anfrage kommt wie am Desktop unverändert drüben an. Fremde Hosts und fremde Ports nicht
    let port = web_app().await;
    let app_url = format!("http://localhost:{port}/seite");
    assert_eq!(key(app.c.local_url(laden.clone(), app_url.clone()).await), "remote.errAppGone", "ein Port, den der PC nicht als Web-App nennt");
    other.js(format!("w.a.set({{ apps: [{{ id: 'app', projectId: 'c:\\\\projects\\\\laden', port: {port}, url: 'http://localhost:{port}', title: 'Laden', process: 'node', pid: 1 }}] }})")).await;
    until("Web-App gemeldet", async || app.c.apps(laden.clone()).len() == 1).await;
    let here = ok(app.c.local_url(laden.clone(), app_url).await);
    let (head, body) = get(&here, "").await;
    let host = here.strip_prefix("http://").unwrap().strip_suffix("/seite").unwrap();
    assert!(head.starts_with("HTTP/1.1 200") && host.starts_with("127.0.0.1:"), "{head}");
    assert_eq!(String::from_utf8_lossy(&body), format!("Web-App für {host}"));
    assert!(get(&here, "Host: boese.example\r\n").await.0.starts_with("HTTP/1.1 403"));
    app.c.close_urls();
    until("Port ist zu", async || tokio::net::TcpStream::connect(host).await.is_err()).await;

    // Hochladen mit Fortschritt und Abbrechen
    let photo = app.dir.join("Foto: 1.jpg");
    std::fs::write(&photo, vec![9u8; 700_000]).unwrap();
    let bar = Arc::new(Bar { seen: AtomicU64::new(0), stop: false });
    let there = ok(app.c.upload(laden.clone(), "Foto: 1.jpg".into(), photo.to_string_lossy().into(), Some(bar.clone())).await);
    assert_eq!((there.starts_with("C:\\Werkbank\\Assets\\"), bar.seen.load(Relaxed)), (true, 700_000));
    assert_eq!(other.js("return w.a.got[0].size").await, 700_000);
    let stop = Arc::new(Bar { seen: AtomicU64::new(0), stop: true });
    assert_eq!(key(app.c.upload(laden.clone(), "zwei.jpg".into(), photo.to_string_lossy().into(), Some(stop)).await), "app.uploadCancelled");
    assert!(app.watch.said.lock().unwrap().iter().all(|k| k != "remote.errFailed"));
    app.quit();
}

/// Am PC geht eine Freigabe auf, von der das Handy noch nichts weiß. Kein Auftrag bestätigt sie, und die App erfährt, was aus ihm wurde
#[tokio::test(flavor = "multi_thread")]
async fn auftrag_bestaetigt_keine_freigabe() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); {SHOP}")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let s1 = app.c.sessions().into_iter().find(|s| s.pty_id.is_some()).unwrap();
    let screen = Arc::new(Screen::default());
    let term = app.c.attach(s1.pty_id.clone().unwrap(), screen.clone(), false);
    until("Frage im Terminal", async || screen.has("Darf ich? 🙂")).await;
    let typed = async || other.js("return w.a.ptys.get('t1').typed").await.as_str().unwrap().to_owned();
    let told = async || {
        until("Meldung", async || !app.watch.unsent.lock().unwrap().is_empty()).await;
        // Es bleibt bei einer
        tokio::time::sleep(Duration::from_millis(800)).await;
        let mut all = app.watch.unsent.lock().unwrap();
        assert_eq!(all.len(), 1);
        all.pop().unwrap()
    };
    let free = async || {
        other.js(format!("{S1} w.a.set(s1(false))")).await;
        until("keine Frage offen", async || app.c.session(s1.id.clone()).is_some_and(|s| s.state == SessionState::Ready)).await;
    };
    let paste = "\x1b[200~Räum\nauf\x1b[201~";
    // Die Frage ist überall bekannt, der App war es gleich. Ein leerer Auftrag wäre ein bloßes Enter
    for (text, lost) in [("Räum\nauf", "Räum\nauf\n"), ("", "\n")] {
        term.send_prompt(text.into());
        let u = told().await;
        assert_eq!((u.why().key.as_str(), u.text().as_str(), u.maybe_arrived(), u.can_send_again()), ("remote.errAsks", lost, false, true));
        assert_eq!(typed().await, "");
    }
    if other.js("return w.submits").await == true {
        // Sie ging eben auf, und das Handy weiß es noch nicht
        free().await;
        other.js(format!("{S1} w.a.st = s1(true)")).await;
        assert_eq!(app.c.session(s1.id.clone()).unwrap().state, SessionState::Ready);
        term.send_prompt("Räum\nauf".into());
        let u = told().await;
        assert_eq!((u.why().key.as_str(), u.can_send_again(), typed().await.as_str()), ("remote.errAsks", true, ""));
        // Noch einmal senden prüft wieder, und beantwortet kommt es an
        u.send_again();
        let u = told().await;
        assert_eq!((u.why().key.as_str(), typed().await.as_str()), ("remote.errAsks", ""));
        free().await;
        u.send_again();
        until("beim dritten Mal", async || typed().await == format!("{paste}\r")).await;
        // Sie geht auf, während der Text schon dort steht
        other.js(format!("{S1} w.a.ptys.get('t1').typed = ''; w.a.pasted = () => {{ w.a.st = s1(true); }}")).await;
        term.send_prompt("Räum\nauf".into());
        let u = told().await;
        assert_eq!((u.why().key.as_str(), u.text().as_str(), u.chars(), u.maybe_arrived(), u.can_send_again()), ("remote.errPasted", "\n", 0, true, false));
        assert_eq!(typed().await, paste);
        assert_eq!(other.js("return w.a.granted").await, 0);
    }
    app.quit();
}

/// Die Leitung reißt kurz vor, beim oder nach dem Abschicken. Drüben steht der Auftrag danach ganz oder gar nicht, nie ein Enter ohne ihn: Allein bestätigte es,
/// was dort gerade gefragt wird. Und die App weiß von jedem, der nicht ankam
#[tokio::test(flavor = "multi_thread")]
async fn abriss_beim_abschicken() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); {SHOP}")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let pty = app.c.sessions().into_iter().find_map(|s| s.pty_id).unwrap();
    let screen = Arc::new(Screen::default());
    let term = app.c.attach(pty, screen.clone(), false);
    until("Frage im Terminal", async || screen.has("Darf ich? 🙂")).await;
    let typed = async || other.js("return w.a.ptys.get('t1').typed").await.as_str().unwrap().to_owned();
    other.js(format!("{S1} w.a.set(s1(false))")).await;
    until("keine Frage offen", async || app.c.sessions().iter().all(|s| s.state != SessionState::WaitingPermission)).await;
    let (mut whole, mut lost, mut bare) = (0, 0, 0);
    for i in 0..16u64 {
        app.connected().await;
        app.watch.unsent.lock().unwrap().clear();
        // Eine leere Eingabe, wie sie ein Mensch vorfände
        other.js("w.a.ptys.get('t1').typed = ''").await;
        let text = format!("Auftrag {i}.");
        let gap = Duration::from_millis(i * 15);
        match i % 4 {
            // Es reißt vorher
            0 => {
                other.js("w.r.cut()").await;
                tokio::time::sleep(gap).await;
                term.send_prompt(text.clone());
            }
            // Zu lange ohne Leitung: Der Text wird abgelehnt, und im selben Augenblick ist sie wieder da
            1 => {
                other.js("w.r.closed = true; w.r.cut()").await;
                tokio::time::sleep(Duration::from_millis(15_300)).await;
                other.js("w.r.closed = false").await;
                term.send_prompt(text.clone());
                app.c.network_changed();
            }
            // Es reißt danach, oder ein Funkloch verschluckt den Text, bevor es reißt
            n => {
                other.js(format!("w.r.mute = {}", n == 3)).await;
                term.send_prompt(text.clone());
                tokio::time::sleep(gap).await;
                other.js("w.r.cut(); w.r.mute = false").await;
            }
        }
        let paste = format!("\x1b[200~{text}\x1b[201~");
        until("Auftrag angekommen oder gemeldet", async || !app.watch.unsent.lock().unwrap().is_empty() || typed().await == format!("{paste}\r")).await;
        // Was noch unterwegs ist, kommt mit der neuen Leitung
        app.connected().await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (typed, why) = (typed().await, app.watch.unsent.lock().unwrap().first().map(|u| u.why().key));
        let told = app.watch.unsent.lock().unwrap().iter().map(|u| u.text()).collect::<String>();
        assert!(["", &paste, &format!("{paste}\r")].contains(&typed.as_str()), "{i}: {typed:?}, gemeldet {told:?}");
        // Nur bei diesen beiden darf drüben etwas stehen. Alle anderen Gründe versprechen, dass nichts hinausging
        assert!(typed.is_empty() || why.as_deref().is_none_or(|k| ["remote.errLost", "remote.errPasted"].contains(&k)), "{i}: {typed:?}, gemeldet mit {why:?}");
        match told.as_str() {
            "" => whole += 1,
            // Der Text kam an, beim Enter riss es
            "\n" => bare += usize::from(typed == paste),
            all => {
                assert_eq!(all, format!("{text}\n"), "{i}: „Noch einmal senden“ schickte nicht beides");
                lost += 1;
            }
        }
    }
    println!("{whole}-mal ganz angekommen, {lost}-mal ganz gemeldet, {bare}-mal fehlte nur das Enter");
    assert!(whole + lost + bare == 16 && whole >= 3 && lost >= 3, "beides muss vorkommen");
    app.quit();
}

/// Ein Webserver aus Node, der Verbindungen offen hält: Durch den Tunnel trägt jede trotzdem nur eine Anfrage, große Inhalte und WebSockets kommen an
#[tokio::test(flavor = "multi_thread")]
async fn web_app_jede_verbindung_eine_anfrage() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); {SHOP}")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let port = other.js("w.got = []; w.srv = process.getBuiltinModule('node:http').createServer((q, s) => { let n = 0; q.on('data', (d) => { n += d.length; }).once('end', () => { w.got.push(q.method + ' ' + q.url + ' ' + n + ' ' + q.headers.connection); s.end('Länge ' + n); }); })
      .on('upgrade', (q, s) => { s.write('HTTP/1.1 101 Switching Protocols\\r\\nUpgrade: websocket\\r\\nConnection: Upgrade\\r\\n\\r\\nda'); s.on('error', () => {}).pipe(s); });
      await new Promise((ok) => w.srv.listen(0, '127.0.0.1', ok)); return w.srv.address().port").await.as_u64().unwrap() as u16;
    let url = local(&other, &app, port).await;
    let host = url.strip_prefix("http://").unwrap().trim_end_matches('/').to_owned();
    let open = async || tokio::net::TcpStream::connect(&host).await.unwrap();
    let evil = "POST /loeschen HTTP/1.1\r\nHost: boese.example\r\nContent-Length: 0\r\n\r\n";

    let got = raw(&mut open().await, format!("GET /a HTTP/1.1\r\nHost: {host}\r\nConnection: keep-alive\r\n\r\n").as_bytes(), "").await;
    assert!(got.starts_with("HTTP/1.1 200") && got.to_lowercase().contains("\r\nconnection: close\r\n") && got.contains("Länge 0"), "{got}");
    let mut big = format!("POST /b HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: 3000000\r\n\r\n").into_bytes();
    big.resize(big.len() + 3_000_000, b'x');
    assert!(raw(&mut open().await, &big, "").await.contains("Länge 3000000"));
    // Die zweite Anfrage gleich hinter der ersten und erst nach der Antwort
    raw(&mut open().await, format!("GET /c HTTP/1.1\r\nHost: {host}\r\n\r\n{evil}").as_bytes(), "").await;
    let mut s = open().await;
    raw(&mut s, format!("GET /d HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(), "Länge 0").await;
    raw(&mut s, evil.as_bytes(), "").await;
    assert_eq!(other.js("return w.got").await, serde_json::json!(["GET /a 0 close", "POST /b 3000000 close", "GET /d 0 close"]));

    let mut s = open().await;
    let ws = |from: &str| format!("GET /ws HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{from}\r\nConnection: keep-alive, Upgrade\r\nUpgrade: websocket\r\n\r\n");
    assert!(raw(&mut s, ws(&host).as_bytes(), "da").await.starts_with("HTTP/1.1 101"));
    for x in ["eins", "zwei"] {
        assert_eq!(raw(&mut s, x.as_bytes(), x).await, x);
    }
    assert!(raw(&mut open().await, ws("boese.example").as_bytes(), "").await.starts_with("HTTP/1.1 403"));
    app.quit();
}

/// Dasselbe mit echten Browsern: Die eigene Seite läuft samt Formular und WebSocket, eine fremde daneben kommt nicht durch
#[tokio::test(flavor = "multi_thread")]
#[ignore = "braucht playwright: PW_ORDNER und die Browser"]
async fn web_app_im_browser() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); {SHOP}")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../probe/browser.mjs");
    let mut node = tokio::process::Command::new("node").arg(script).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut said = BufReader::new(node.stdout.take().unwrap()).lines();
    let port = said.next_line().await.unwrap().expect("Port").parse().unwrap();
    let url = local(&other, &app, port).await;
    node.stdin.take().unwrap().write_all(format!("{url}\n").as_bytes()).await.unwrap();
    while let Some(l) = said.next_line().await.unwrap() {
        println!("{l}");
    }
    assert!(node.wait().await.unwrap().success());
    app.quit();
}

/// Der Normalfall: Der Proxy verlangt einen Code. Vom Link über den Neustart bis zum geänderten Code
#[tokio::test(flavor = "multi_thread")]
async fn mit_code_samt_neustart() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); {SHOP}")).await;
    let link = invite(&other, "a", "w.ALL").await;
    let bare = link.split('~').next().unwrap().to_owned();
    // Ein Link ohne Code: Die App fragt danach, erst falsch, dann richtig
    let info = ok(app.c.check_link(bare.clone()));
    assert!(!info.has_code && ok(app.c.check_link(link.clone())).has_code);
    assert_eq!(key(app.c.join(bare.clone()).await), "remote.relayCodeNeeded");
    assert_eq!((app.c.pairing(), app.c.peers().len()), (None, 0));
    assert_eq!(key(app.c.set_proxy_code(info.proxy_host.clone(), "kurz".into())), "remote.errProxyCode");
    ok(app.c.set_proxy_code(info.proxy_host.clone(), "ganz-falsch-geraten".into()));
    assert_eq!(key(app.c.join(bare.clone()).await), "remote.relayCodeWrong");
    ok(app.c.set_proxy_code(info.proxy_host, CODE.into()));
    app.pair(&other, "a", &bare).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;

    // Neustart: Der letzte Stand steht schon da, bevor es Netz gibt
    let (dir, safe) = app.quit();
    let app = App::open(dir, safe).unwrap();
    assert_eq!((app.c.sessions().len(), app.c.projects().len(), app.c.peers().len()), (3, 2, 1));
    assert!(app.c.projects().iter().all(|p| p.offline) && !app.c.rights(app.c.sessions()[0].id.clone()).online);
    app.c.start();
    app.connected().await;
    assert_eq!(app.locked(), None);
    // Der Code und die Namen liegen nur verschlüsselt auf dem Gerät
    for f in std::fs::read_dir(app.dir.join("daten")).unwrap() {
        let b = std::fs::read(f.unwrap().path()).unwrap();
        for secret in [CODE, "Büro-PC", "laden"] {
            assert!(!b.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} liegt offen da");
        }
    }

    // Der Betreiber ändert den Code
    app.watch.parts.lock().unwrap().clear();
    other.js(format!("await w.r.restart('{NEW}'); await w.a.hub.setup({{ code: '{NEW}' }})")).await;
    until("App sagt, dass der Code nicht mehr gilt", async || app.locked().as_deref() == Some("remote.relayCodeWrong")).await;
    until("und meldet es", async || app.saw(Part::Peers)).await;
    let peer = app.c.peers()[0].clone();
    assert_eq!(peer.proxy_error.unwrap().params["host"], peer.proxy_host);
    assert_eq!(app.c.sessions().len(), 3, "der letzte Stand bleibt zu sehen");
    // Auch ein Neustart vergisst das nicht
    let app = app.restart();
    until("nach dem Neustart noch gesperrt", async || app.locked().is_some()).await;
    ok(app.c.set_proxy_code(peer.proxy, NEW.into()));
    app.connected().await;
    let app = app.restart();
    app.connected().await;
    assert_eq!((app.locked(), app.c.sessions().len()), (None, 3));
    // Ein zweiter PC: Der Link bringt den Code mit, niemand tippt etwas
    other.js(format!("w.b = await w.pc('Laptop', w.r, '{NEW}'); w.b.set({{ projects: [w.project('laden')], sessions: [w.session('s9', 'laden', {{ ptyId: 't9', live: {{ pid: 1, status: 'idle', where: 'hier', startedAt: 1, statusAt: 5 }} }})] }}); w.b.term('t9', 'laden', 's9'); w.b.print('t9', 'nur ansehen ')")).await;
    let link = invite(&other, "b", "w.LOOK").await;
    app.pair(&other, "b", &link).await;
    until("Projekte beider PCs", async || app.c.projects().len() == 3).await;
    // Dort nur ansehen: Die App weiß es vorher und kennt den Grund
    let laptop = app.c.peers().into_iter().find(|p| p.name == "Laptop").unwrap();
    let there = app.c.projects().into_iter().find(|p| p.peer == laptop.id).unwrap();
    let r = app.c.rights(there.id.clone());
    assert_eq!((r.online, r.may, r.work, r.why.map(|w| w.key)), (true, false, false, Some("remote.farView".into())));
    assert_eq!(key(app.c.open_shell(there.id.clone(), String::new(), None, 60, 20).await), "remote.errRight");
    // Auch Getipptes bleibt nicht still, und drüben kommt nichts an
    until("Sitzung am Laptop", async || !app.c.sessions_of(there.id.clone()).is_empty()).await;
    let pty = app.c.sessions_of(there.id)[0].pty_id.clone().unwrap();
    let screen = Arc::new(Screen::default());
    let term = app.c.attach(pty.clone(), screen.clone(), false);
    until("Terminal vom Laptop", async || screen.has("nur ansehen")).await;
    term.send_prompt("geheim".into());
    until("Absage", async || app.watch.unsent.lock().unwrap().len() == 1).await;
    let lost = app.watch.unsent.lock().unwrap()[0].clone();
    assert_eq!((lost.id(), lost.text().trim_end(), lost.maybe_arrived(), lost.can_send_again(), lost.why().key.as_str()), (pty, "geheim", false, false, "remote.errRight"));
    assert_eq!(other.js("return w.b.ptys.get('t9').typed").await, "");
    app.quit();
}

/// Gesperrter Sicherheitsspeicher, Hintergrund, Nachsehen, getrennte Verbindung
#[tokio::test(flavor = "multi_thread")]
async fn hintergrund_und_ende() {
    let safe = Arc::new(Safe { key: SoftKey::new(Duration::ZERO), locked: AtomicBool::new(true) });
    let dir = folder();
    assert_eq!(App::open(dir.clone(), safe.clone()).err().map(|Fail::Failed { phrase }| phrase.key).as_deref(), Some("app.errVault"));
    safe.locked.store(false, Relaxed);
    let (other, app) = (Other::start(), App::open(dir, safe).unwrap());
    app.c.start();
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); {SHOP}")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let film = {
        other.js("w.a.asset('v1', 'laden', 'Film.mp4', w.Buffer.from('Werkbank!'), { type: 'video/mp4', kind: 'video' })").await;
        until("Film da", async || !app.c.assets(app.c.projects()[0].id.clone()).is_empty()).await;
        app.c.media_url(FileKind::Asset, app.c.assets(app.c.projects()[0].id.clone())[0].id.clone(), None)
    };
    app.c.foreground(false);
    until("PC merkt, dass das Handy weg ist", async || other.js("return w.a.hub.state().peers[0]?.status ?? ''").await != "verbunden").await;
    // Während die App schläft, wird drüben etwas fertig. Das Netz braucht nach dem Aufwachen einen Moment: Bis dahin gilt der alte Stand nicht als Antwort
    other.js("w.a.set({ sessions: w.a.st.sessions.map((s) => s.id === 's2' ? { ...s, attention: { reason: 'done', at: 9 } } : s) }); w.r.closed = true; w.r.cut(); setTimeout(() => { w.r.closed = false; }, 1500)").await;
    let t = Instant::now();
    let needs = app.c.glance(20).await;
    assert_eq!((needs.len(), needs.iter().any(|s| s.title == "s2" && s.state == SessionState::Done)), (2, true));
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    app.c.foreground(true);
    app.connected().await;
    assert_eq!(get(&film, "").await.1, b"Werkbank!", "Adressen gelten nach dem Hintergrund weiter");
    // Ein PC, der aus ist, hält das Nachsehen nicht auf
    app.c.foreground(false);
    other.js("w.a.hub.close()").await;
    let t = Instant::now();
    assert_eq!(app.c.glance(20).await.len(), 2, "der letzte Stand bleibt");
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    app.c.foreground(true);
    other.js("w.a.make(); w.a.hub.start()").await;
    app.connected().await;
    // Der PC trennt. Kann er es beweisen, wirkt es sofort; sonst bleibt der PC mit einem Hinweis stehen, und nichts ist gelöscht
    let proves = other.js("return w.proves.werkbank && w.proves.proxy").await == true;
    other.js("w.a.hub.remove(w.a.hub.state().peers[0].id)").await;
    if proves {
        until("getrennt", async || app.c.peers().first().is_none_or(|p| p.status == PeerStatus::Removed)).await;
        until("Projekte sind weg", async || app.c.projects().is_empty()).await;
    } else {
        until("laut Proxy getrennt", async || app.c.peers()[0].said_removed).await;
        assert!(app.c.peers()[0].status == PeerStatus::Offline && !app.c.projects().is_empty());
        app.c.remove_peer(app.c.peers()[0].id.clone());
        until("weg", async || app.c.peers().is_empty() && app.c.projects().is_empty()).await;
    }
    app.quit();
}

/// Der Betreiber hat den Code geändert, seit der Link verschickt wurde: Der Mensch trägt den neuen ein und versucht denselben Link noch einmal
#[tokio::test(flavor = "multi_thread")]
async fn alter_code_im_link() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); {SHOP}")).await;
    let link = invite(&other, "a", "w.ALL").await;
    let old = other.js("const c = w.Buffer.from('laengst-geaendert'); return w.Buffer.concat([w.Buffer.from([c.length]), w.Buffer.from(w.sha(c), 'hex').subarray(0, 4), c]).toString('base64url')").await;
    let stale = format!("{}~{}", link.split('~').next().unwrap(), old.as_str().unwrap());
    let info = ok(app.c.check_link(stale.clone()));
    assert!(info.has_code);
    assert_eq!(key(app.c.join(stale.clone()).await), "remote.relayCodeWrong");
    // Ohne neuen Code bleibt es dabei, und ein falscher eigener hilft auch nicht
    assert_eq!(key(app.c.join(stale.clone()).await), "remote.relayCodeWrong");
    ok(app.c.set_proxy_code(info.proxy_host.clone(), "auch-nicht-richtig".into()));
    assert_eq!(key(app.c.join(stale.clone()).await), "remote.relayCodeWrong");
    ok(app.c.set_proxy_code(info.proxy_host, CODE.into()));
    app.pair(&other, "a", &stale).await;
    // Behalten hat er den richtigen
    let app = app.restart();
    app.connected().await;
    assert_eq!(app.locked(), None);
    app.quit();
}

/// Viel Stand, ständig in Bewegung: Meldungen kommen gebündelt, Abfragen bleiben schnell
#[tokio::test(flavor = "multi_thread")]
async fn viel_stand_in_bewegung() {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}');
      const P = [...Array(60)].map((_, i) => w.project('p' + i)), S = [...Array(3000)].map((_, i) => w.session('s' + i, 'p' + i % 60, {{ title: 'Sitzung Nummer ' + i, lastPrompt: 'Bitte sieh dir noch einmal an, was hier passiert '.repeat(3), lastActivity: i }}));
      const A = [...Array(5000)].map((_, i) => ({{ id: 'a' + i, projectId: 'c:\\\\projects\\\\p' + i % 60, name: 'Datei ' + i + '.png', path: 'C:\\\\Projects\\\\p' + i % 60 + '\\\\Datei ' + i + '.png', kind: 'image', by: 'claude', at: i, size: 1000 }}));
      w.a.set({{ projects: P, sessions: S, assets: A }})")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("alles da", async || app.c.sessions().len() == 3000).await;
    wait(600).await;
    let before = app.watch.calls.load(Relaxed);
    // Zwanzigmal je Sekunde ändert sich eine Sitzung, fünf Sekunden lang
    other.js("w.n = 0; w.t = setInterval(() => { const s = [...w.a.st.sessions]; s[w.n % 3000] = { ...s[w.n % 3000], title: 'Neu ' + ++w.n }; w.a.set({ sessions: s }); }, 50)").await;
    let (mut all, mut board) = (Vec::new(), Vec::new());
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        let t = Instant::now();
        assert_eq!(app.c.sessions().len(), 3000);
        all.push(t.elapsed());
        let t = Instant::now();
        app.c.board(None, 200);
        board.push(t.elapsed());
        wait(100).await;
    }
    other.js("clearInterval(w.t)").await;
    let calls = app.watch.calls.load(Relaxed) - before;
    let last = other.js("return 'Neu ' + w.n").await;
    until("letzte Änderung ist da", async || app.c.sessions().iter().any(|s| last == s.title.as_str())).await;
    all.sort();
    board.sort();
    println!("{calls} Meldungen in 5 s; Median alle Sitzungen {:?}, Tafel {:?}, schlechteste {:?} und {:?}", all[all.len() / 2], board[board.len() / 2], all[all.len() - 1], board[board.len() - 1]);
    assert!((5..=25).contains(&calls), "{calls} Meldungen");
    app.quit();
}

/// Tausendmal Terminal auf und zu, wie beim Blättern durch Sitzungen: Nichts bleibt liegen, weder hier noch auf der Leitung
#[tokio::test(flavor = "multi_thread")]
#[ignore = "vier Minuten: Nach hundert schnellen lässt der PC nur noch zehn je Sekunde zu"]
async fn tausendmal_angehaengt() {
    // In einem eigenen Prozess, sonst zählt mit, was andere Prüfungen daneben gerade brauchen
    if std::env::var_os("WB_ALLEIN").is_none() {
        let o = tokio::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "tausendmal_angehaengt", "--ignored", "--nocapture"]).env("WB_ALLEIN", "1").output().await.unwrap();
        println!("{}", String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.contains("belegt")).collect::<Vec<_>>().join("\n"));
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        return;
    }
    let held = || (LIVE.load(Relaxed) / 1024, BLOCKS.load(Relaxed));
    // So lange merkt sich die Leitung, wie weit ein abgehängtes Terminal war
    const GRACE: u64 = 63_000;
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); {SHOP} w.a.print('t1', 'Zeile mit etwas Text\\r\\n'.repeat(2000))")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let pty = app.c.board(None, 1).needs[0].pty_id.clone().unwrap();
    let rounds = async |n: usize| {
        for _ in 0..n {
            let screen = Arc::new(Screen::default());
            let term = app.c.attach(pty.clone(), screen.clone(), false);
            until("Bild da", async || screen.has("Zeile mit etwas Text")).await;
            term.detach();
        }
    };
    let t = Instant::now();
    rounds(50).await;
    let each = t.elapsed() / 50;
    wait(GRACE).await;
    let before = held();
    rounds(950).await;
    let busy = held();
    wait(GRACE).await;
    let after = held();
    println!("Anhängen je {each:?}; belegt (KB, Stücke) vor 950 Anhängen {before:?}, gleich danach {busy:?}, eine Minute später {after:?}");
    // Der Text allein hat 43 KB. Er geht mit dem Abhängen, was die Leitung sich merkt, eine Minute später
    assert!(busy.0 - before.0 < 5_000, "Bildschirme bleiben liegen");
    assert!(after.0 - before.0 < 200 && after.1 - before.1 < 200, "etwas bleibt für immer liegen");
    app.quit();
}

/* ---------------------------------------------------------------- Was am PC verschwindet und wiederkommt */

/// Ein gekoppelter PC mit zwei Projekten und der Shell „sh“ in „laden“. Liefert dazu die Kennungen von Projekt und Shell
async fn shop() -> (Other, App, String, String) {
    let (other, app) = (Other::start(), App::new());
    other.js(format!("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); {SHOP} w.a.term('sh', 'laden'); w.a.print('sh', 'Prompt> ');")).await;
    app.pair(&other, "a", &invite(&other, "a", "w.ALL").await).await;
    until("Stand da", async || app.c.sessions().len() == 3).await;
    let laden = app.c.projects().into_iter().find(|p| p.name == "laden").unwrap().id;
    until("Terminals da", async || names(&app, &laden) == ["sh", "t1"]).await;
    let sh = app.c.terms(laden.clone()).into_iter().find(|t| t.name == "sh").unwrap().id;
    (other, app, laden, sh)
}
fn names(app: &App, project: &str) -> Vec<String> {
    let mut all: Vec<_> = app.c.terms(project.into()).into_iter().map(|t| t.name).collect();
    all.sort();
    all
}
/// Freigabe für das Handy: w.ALL oder das hier
const NOTHING: &str = "{ projects: 'keine', ids: [], level: 'lesen' }";
async fn share(other: &Other, what: &str) {
    other.js(format!("w.a.hub.update(w.a.hub.state().peers[0].id, {{ share: {what} }})")).await;
}

/// Entzogen ist nicht zu Ende: Die Anzeigen bleiben angehängt, und mit der Freigabe kommt alles von selbst wieder
#[tokio::test(flavor = "multi_thread")]
async fn freigabe_weg_und_wieder_da() {
    let (other, app, laden, sh) = shop().await;
    let (shell, claude) = (Arc::new(Screen::default()), Arc::new(Screen::default()));
    let term = app.c.attach(sh, shell.clone(), false);
    let _claude = app.c.attach(app.c.sessions().into_iter().find_map(|s| s.pty_id).unwrap(), claude.clone(), false);
    until("beide zu sehen", async || shell.has("Prompt>") && claude.has("Darf ich?")).await;
    for _ in 0..2 {
        share(&other, NOTHING).await;
        until("weg", async || app.c.projects().is_empty() && shell.order().ends_with('A') && claude.order().ends_with('A')).await;
        // Auch das nachgereichte Ende käme bis dahin
        wait(2500).await;
        assert_eq!((*shell.end.lock().unwrap(), *claude.end.lock().unwrap()), (None, None), "kein Ende");
        assert!(shell.has("Prompt>") && app.c.terms(laden.clone()).is_empty(), "der Bildschirm bleibt, die Liste ist leer");
        share(&other, "w.ALL").await;
        until("Terminals wieder in der Liste", async || names(&app, &laden) == ["sh", "t1"]).await;
        until("beide wieder da", async || shell.order().ends_with('C') && claude.order().ends_with('C')).await;
    }
    assert_eq!(shell.order().matches('A').count(), 2, "je Verschwinden einmal: {}", shell.order());
    other.js("w.a.print('sh', 'laeuft noch'); w.a.print('t1', 'laeuft noch')").await;
    until("Neues", async || shell.has("laeuft noch") && claude.has("laeuft noch")).await;
    term.write(b"abc".to_vec());
    until("getippt", async || other.js("return w.a.ptys.get('sh').typed").await == "abc").await;
    assert!(app.watch.unsent.lock().unwrap().is_empty());
    // Und ein wirkliches Ende bleibt eines
    other.js("w.a.exit('sh', 3)").await;
    until("zu Ende", async || *shell.end.lock().unwrap() == Some(3)).await;
    until("aus der Liste", async || names(&app, &laden) == ["t1"]).await;
    app.quit();
}
/// Der PC startet neu: Seine Terminals gibt es nicht mehr, gemeldet hat das niemand. Die Liste stimmt danach wieder, und behauptet wird kein Ende
#[tokio::test(flavor = "multi_thread")]
async fn neustart_des_pcs() {
    let (other, app, laden, sh) = shop().await;
    let shell = Arc::new(Screen::default());
    let _term = app.c.attach(sh, shell.clone(), false);
    until("Shell", async || shell.has("Prompt>")).await;
    other.js("w.a.hub.close(); w.a.ptys = new Map(); w.a.term('neu', 'laden'); w.a.make(); w.a.hub.start()").await;
    until("gerade nicht da", async || shell.order().ends_with('A')).await;
    until("neue Liste", async || names(&app, &laden) == ["neu"]).await;
    wait(2500).await;
    assert_eq!((*shell.end.lock().unwrap(), shell.has("Prompt>")), (None, true));
    app.quit();
}
/// Während eines kurzen Abrisses geht am PC eine Shell auf und eine zu. „Verbunden“ bleibt dabei stehen, die Liste muss trotzdem stimmen. Ebenso nach dem Hintergrund
#[tokio::test(flavor = "multi_thread")]
async fn liste_nach_abriss_und_hintergrund() {
    let (other, app, laden, _) = shop().await;
    // Ein zweiter PC, der gerade nicht da ist, behält seine Einträge und stört nicht
    other.js("w.b = await w.pc('Laptop', w.r); w.b.set({ projects: [w.project('werft')] }); w.b.term('kran', 'werft')").await;
    app.pair(&other, "b", &invite(&other, "b", "w.ALL").await).await;
    until("Projekt vom Laptop", async || app.c.projects().iter().any(|p| p.name == "werft")).await;
    let werft = app.c.projects().into_iter().find(|p| p.name == "werft").unwrap().id;
    until("seine Shell", async || names(&app, &werft) == ["kran"]).await;
    other.js("w.r.closed = true; w.r.cut(); await w.wait(200); w.a.term('neu', 'laden'); w.a.exit('sh', 0); w.a.ptys.delete('sh'); await w.wait(1200); w.r.closed = false").await;
    until("Liste nach dem Abriss", async || names(&app, &laden) == ["neu", "t1"]).await;
    app.c.foreground(false);
    until("PC merkt es", async || other.js("return w.a.hub.state().peers[0]?.status ?? ''").await != "verbunden").await;
    other.js("w.a.term('später', 'laden'); w.a.exit('neu', 0); w.a.ptys.delete('neu')").await;
    app.c.foreground(true);
    until("Liste nach dem Hintergrund", async || names(&app, &laden) == ["später", "t1"] && names(&app, &werft) == ["kran"]).await;
    app.quit();
}
/// Abhängen und gleich wieder anhängen, während Ausgabe läuft: Es fehlt nichts, nichts kommt doppelt
#[tokio::test(flavor = "multi_thread")]
async fn keine_luecke_beim_wechseln() {
    for every in [5u64, 20, 100] {
        let (other, app, _, sh) = shop().await;
        let screen = Arc::new(Screen::default());
        let mut term = app.c.attach(sh.clone(), screen.clone(), false);
        until("Shell", async || screen.has("Prompt>")).await;
        other.js(format!("w.n = 0; w.t = setInterval(() => w.a.print('sh', `[${{w.n++}} 🙂ä]`), {every}); return 1")).await;
        for i in 0..40u64 {
            wait(150 + i * 37 % 113).await;
            if i % 5 == 0 {
                term.resize(60 + i as u16, 20);
            }
            term.detach();
            if i % 3 == 0 {
                wait(60).await;
            }
            term = app.c.attach(sh.clone(), screen.clone(), true);
        }
        other.js("clearInterval(w.t); return 1").await;
        let all = other.js("return w.a.ptys.get('sh').text").await.as_str().unwrap().to_owned();
        let shown = || screen.text.lock().unwrap().clone();
        let t = Instant::now();
        while shown() != all && t.elapsed() < Duration::from_secs(5) {
            wait(50).await;
        }
        let count = |s: &str| s.matches('[').count();
        println!("alle {every} ms eine Zeile, 40 Wechsel: {} von {} Zeilen zu sehen, {} Neuanfänge", count(&shown()), count(&all), screen.resets.load(Relaxed));
        assert!(shown() == all && screen.resets.load(Relaxed) == 1);
        app.quit();
    }
}
/// Das System lässt die App nachsehen, und währenddessen öffnet sie jemand: Danach bleibt sie verbunden
#[tokio::test(flavor = "multi_thread")]
async fn nachsehen_und_oeffnen() {
    let (other, app, ..) = shop().await;
    app.c.foreground(false);
    until("PC merkt es", async || other.js("return w.a.hub.state().peers[0]?.status ?? ''").await != "verbunden").await;
    other.js("w.r.closed = true; w.r.cut()").await;
    let look = tokio::spawn({
        let c = app.c.clone();
        async move { c.glance(20).await.len() }
    });
    wait(500).await;
    app.c.foreground(true);
    wait(500).await;
    other.js("w.r.closed = false").await;
    assert_eq!(look.await.unwrap(), 1);
    wait(1000).await;
    ok(app.c.history(app.c.sessions()[0].id.clone(), None).await);
    // Auch ganz ohne Anlass zum Warten legt es nicht auf, solange die App vorne ist
    app.c.glance(5).await;
    wait(1000).await;
    ok(app.c.history(app.c.sessions()[0].id.clone(), None).await);
    // Im Hintergrund legt es weiterhin auf
    app.c.foreground(false);
    app.c.glance(5).await;
    until("aufgelegt", async || other.js("return w.a.hub.state().peers[0]?.status ?? ''").await != "verbunden").await;
    app.quit();
}
/// Nach ein paar Sekunden ohne Netz ist die Web-App aus dem Stand verschwunden. Kommt sie wieder, gilt die alte Adresse, denn nur die kennt die offene Seite
#[tokio::test(flavor = "multi_thread")]
async fn web_app_nach_langem_abriss() {
    let (other, app, laden, _) = shop().await;
    let here = local(&other, &app, web_app().await).await;
    assert!(get(&here, "").await.0.starts_with("HTTP/1.1 200"));
    other.js("w.r.closed = true; w.r.cut()").await;
    until("aus dem Stand", async || app.c.apps(laden.clone()).is_empty()).await;
    let host = here.strip_prefix("http://").unwrap().trim_end_matches('/').to_owned();
    until("zu", async || tokio::net::TcpStream::connect(&host).await.is_err()).await;
    other.js("w.r.closed = false").await;
    until("Port wieder offen", async || tokio::net::TcpStream::connect(&host).await.is_ok()).await;
    assert!(get(&here, "").await.0.starts_with("HTTP/1.1 200"));
    app.quit();
}
/// Eine Shell, die Einfügeklammern versteht, bekommt sie auch nach dem Wiederkommen. Ohne sie führte sie jede Zeile des Eingefügten sofort aus
#[tokio::test(flavor = "multi_thread")]
async fn eingefuegtes_bleibt_eingefuegt() {
    let (other, app, _, sh) = shop().await;
    other.js(r"w.a.print('sh', '\x1b[?2004h$ ')").await;
    let screen = Arc::new(Screen::default());
    let term = app.c.attach(sh.clone(), screen.clone(), false);
    until("Shell", async || screen.has("$ ")).await;
    term.detach();
    let term = app.c.attach(sh, screen.clone(), true);
    until("wieder da", async || screen.order().ends_with("WC")).await;
    term.paste("eins\nzwei".into());
    until("drüben", async || other.js("return w.a.ptys.get('sh').typed").await == "\x1b[200~eins\rzwei\x1b[201~").await;
    app.quit();
}

/* ---------------------------------------------------------------- Antworten auf Freigaben */

/// Claude in t1 stellt zwei Fragen hintereinander. w.hit sagt, welche Taste welche Frage traf
const TWICE: &str = r"w.hit = []; w.q = 1; const type = w.a.type.bind(w.a);
    w.a.type = (t, d) => { type(t, d); if (t.info.id !== 't1') return; w.hit.push(w.q + d); const q = ++w.q; setTimeout(() => w.a.print('t1', q < 3 ? `\x1b[2JFrage ${q}?` : '\x1b[2Jfertig'), 120); };
    w.a.print('t1', 'Frage 1?')";
async fn asked() -> (Other, App, Arc<Term>, Arc<Screen>) {
    let (other, app, laden, _) = shop().await;
    other.js(TWICE).await;
    let pty = app.c.terms(laden).into_iter().find(|t| t.name == "t1").unwrap().id;
    let screen = Arc::new(Screen::default());
    let term = app.c.attach(pty, screen.clone(), false);
    until("Frage 1", async || screen.has("Frage 1?") && screen.order().ends_with('C')).await;
    (other, app, term, screen)
}
async fn hits(other: &Other) -> String {
    other.js("return w.hit.join(' ')").await.as_str().unwrap().to_owned()
}
/// Grund, vielleicht angekommen, noch einmal sendbar
fn lost(app: &App) -> Vec<(String, bool, bool)> {
    app.watch.unsent.lock().unwrap().iter().map(|u| (u.why().key, u.maybe_arrived(), u.can_send_again())).collect()
}
/// Über eine Leitung mit 0,6 s hin und ebenso viel zurück: Der zweite Tipp erteilt nicht die zweite Freigabe, solange noch die erste zu sehen ist
#[tokio::test(flavor = "multi_thread")]
async fn zwei_freigaben_ueber_eine_langsame_leitung() {
    let (other, app, term, screen) = asked().await;
    other.js("w.r.lag = 300").await;
    let at = Instant::now();
    let first = tokio::spawn({
        let term = term.clone();
        async move { term.answer(b"1".to_vec()).await }
    });
    for _ in 0..4 {
        wait(200).await;
        assert!(!term.answer(b"1".to_vec()).await, "die erste läuft noch");
        assert!(!screen.has("Frage 2?"));
    }
    assert!(first.await.unwrap() && screen.has("Frage 2?"), "{}", screen.order());
    println!("zurück nach {:?}", at.elapsed());
    assert_eq!(hits(&other).await, "11");
    assert!(term.answer(b"1".to_vec()).await && screen.has("fertig"));
    assert_eq!((hits(&other).await.as_str(), lost(&app).len()), ("11 21", 0));
    app.quit();
}
/// Die zweite Frage kommt erst, nachdem Claude eine Weile gearbeitet hat. Wer dazwischen unentwegt „1“ antwortet, trifft sie erst, wenn sie in der Liste steht und zu sehen ist
#[tokio::test(flavor = "multi_thread")]
async fn claude_arbeitet_zwischen_zwei_freigaben() {
    let (other, app, term, screen) = asked().await;
    // Wie Werkbank: Das Terminal kommt sofort, der Stand erst, wenn sie 120 ms später die Statusdatei liest
    other.js("w.r.lag = 300; const type = Object.getPrototypeOf(w.a).type.bind(w.a), stands = (status) => setTimeout(() => w.a.set({ sessions: w.a.st.sessions.map((s) => s.id === 's1' ? { ...s, live: { ...s.live, status, statusAt: Date.now() } } : s) }), 120);
        w.a.type = (t, d) => { type(t, d); if (t.info.id !== 't1') return; w.hit.push(w.q + d); if (w.q++ > 1) return stands('idle');
          w.a.print('t1', '\\x1b[2Jarbeitet'); stands('busy'); setTimeout(() => { w.q = 2; w.a.print('t1', '\\x1b[2JFrage 2?'); stands('waiting'); }, 1500); };").await;
    let state = || app.c.sessions().into_iter().find(|s| s.pty_id.as_deref() == Some(&term.id())).unwrap().state;
    assert!(term.answer(b"1".to_vec()).await && screen.has("arbeitet") && !screen.has("Frage 2?"));
    assert_eq!(state(), SessionState::Busy, "zurück, sobald die Liste es weiß");
    let mut early = 0;
    while !term.answer(b"1".to_vec()).await {
        early += 1;
        assert_eq!(hits(&other).await, "11", "blind geantwortet");
        wait(20).await;
    }
    println!("{early} Versuche dazwischen");
    assert!(early > 10 && screen.has("Frage 2?"));
    until("fertig", async || state() == SessionState::Ready).await;
    assert_eq!((hits(&other).await.as_str(), lost(&app).len()), ("11 21", 0));
    app.quit();
}
/// Reißt es nach dem Absenden, weiß es niemand; ohne Leitung geht nichts hinaus. Nachgereicht wird beides nie
#[tokio::test(flavor = "multi_thread")]
async fn antwort_beim_abriss() {
    let (other, app, term, screen) = asked().await;
    let back = async |n: usize| until("wieder da", async || screen.order().matches('C').count() == n && screen.order().ends_with('C')).await;
    other.js("w.r.lag = 400").await;
    let sent = tokio::spawn({
        let term = term.clone();
        async move { term.answer(b"1".to_vec()).await }
    });
    wait(150).await;
    other.js("w.r.lag = 0; w.r.closed = true; w.r.cut()").await;
    assert!(!sent.await.unwrap());
    until("gemeldet", async || lost(&app).len() == 1).await;
    wait(300).await;
    let at = Instant::now();
    assert!(!term.answer(b"1".to_vec()).await && at.elapsed() < Duration::from_millis(500), "ohne Leitung sofort");
    until("auch gemeldet", async || lost(&app).len() == 2).await;
    assert_eq!(lost(&app), [("remote.errLost".into(), true, false), ("remote.errOffline".into(), false, false)]);
    other.js("w.r.closed = false").await;
    back(2).await;
    wait(1500).await;
    assert_eq!((hits(&other).await.as_str(), lost(&app).len()), ("", 2));
    // Auf der neuen Leitung, mit dem Bild von jetzt, geht es wieder
    assert!(term.answer(b"1".to_vec()).await && screen.has("Frage 2?"));
    // Nicht mehr freigegeben
    share(&other, NOTHING).await;
    until("gerade nicht zu haben", async || screen.order().ends_with('A')).await;
    assert!(!term.answer(b"1".to_vec()).await);
    until("abgelehnt", async || lost(&app).len() == 3).await;
    assert_eq!((lost(&app).pop().unwrap(), hits(&other).await), (("remote.errRefused".into(), false, false), "11".into()));
    app.quit();
}
/// Antworten und gleich weg: Sie kommt an, und niemand meldet etwas
#[tokio::test(flavor = "multi_thread")]
async fn antworten_und_gleich_weg() {
    let (other, app, term, _) = asked().await;
    other.js("w.r.lag = 100").await;
    let sent = tokio::spawn({
        let term = term.clone();
        async move { term.answer(b"1".to_vec()).await }
    });
    wait(30).await;
    term.detach();
    assert!(!sent.await.unwrap());
    until("angekommen", async || hits(&other).await == "11").await;
    wait(1000).await;
    assert_eq!((hits(&other).await.as_str(), lost(&app).len()), ("11", 0));
    app.quit();
}
