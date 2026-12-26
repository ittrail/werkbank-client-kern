//! Ein Terminal, wie es die App benutzt. Ausgabe wird gebündelt weitergereicht, Eingaben gehen der Reihe nach hinaus.
use crate::{
    client::Core,
    engine::{Engine, Hold},
    rt::{now, rt, shield, while_wanted},
    traits::TermSink,
    unsent::Unsent,
};
use leitung::Submitted;
use std::{
    future::poll_fn,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    task::Poll,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::block_in_place,
    time::{sleep, timeout},
};

/// So lange sammelt sich Ausgabe, wenn sie schnell kommt: Ein Bild dauert 8 bis 16 ms, öfter sieht es niemand
const GATHER: Duration = Duration::from_millis(8);
const CHUNK: usize = 64 * 1024;
/// Claude Code braucht nach dem Einfügen einen Augenblick, sonst gehört das Enter noch zum Text
const BREATH: Duration = Duration::from_millis(150);
/// So lange darf Getipptes hier liegen, wie es auch auf die Leitung warten dürfte. Zeitgeber stehen, während das Gerät schläft, darum gilt die Uhr (ms)
const STALE: i64 = 15_000;
/// So lange nach der letzten Ausgabe gilt ein Bild als fertig: Claude malt es in mehreren Stücken
const STILL: Duration = Duration::from_millis(300);
/// So lange darf es nach einer Antwort auf sich warten lassen. Danach hat die Taste nichts verändert, und das alte Bild ist das aktuelle
const SILENT: Duration = Duration::from_secs(3);
/// Hört die Ausgabe nicht auf, arbeitet dort etwas, und keine Frage wartet
const ENDLESS: Duration = Duration::from_secs(5);
/// So lange nach der Quittung darf in der Liste noch die beantwortete Frage stehen: Werkbank sieht nach 120 ms nach und schickt den Stand alle 400 ms, der Rest gehört Claude.
/// Danach fragt es wohl schon das Nächste, und in der Liste ändert sich nichts
const TOLD: Duration = Duration::from_millis(1500);
/// So lange wartet jemand, der einfügen will, höchstens auf die Auskunft, was dort läuft
const SURE: Duration = Duration::from_secs(1);
/// Ende von Eingefügtem
pub const PASTED: &str = "\x1b[201~";

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Ein Absturz unter der Sperre hinterlässt hier nie etwas Halbes, das gefährlicher wäre als stehen zu bleiben
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/* ---------------------------------------------------------------- Was zu sehen ist */

#[derive(Default)]
struct Seen {
    named: Vec<String>,
    attached: Vec<String>,
    session: String,
}
/// Nur Gesehenes bestimmt am PC die Größe eines Terminals und wird nicht von selbst geparkt. Angehängte Terminals zählen immer dazu
pub struct Eyes {
    engine: Arc<dyn Engine>,
    now: Mutex<Seen>,
}
impl Eyes {
    pub fn new(engine: Arc<dyn Engine>) -> Arc<Self> {
        Arc::new(Eyes { engine, now: Mutex::default() })
    }
    fn tell(&self, f: impl FnOnce(&mut Seen)) {
        let mut n = lock(&self.now);
        f(&mut n);
        let mut all = n.named.clone();
        for x in &n.attached {
            if !all.contains(x) {
                all.push(x.clone());
            }
        }
        // Unter der Sperre, damit zwei Meldungen einander nicht überholen; die Leitung ruft von hier aus nicht zurück
        self.engine.viewing(&all, &n.session);
    }
    pub fn viewing(&self, ptys: Vec<String>, session: String) {
        self.tell(|n| (n.named, n.session) = (ptys, session));
    }
}

/* ---------------------------------------------------------------- Term */

/// Ein Auftrag an Claude. Ist dort gerade etwas zu bestätigen, täte das Enter es ungefragt. Ob es so ist, weiß im selben Augenblick nur der PC, darum
/// fügt er ein, sieht nach und schickt ab. since: seit wann der Mensch darauf wartet
pub async fn prompt(core: &Arc<Core>, pty: &str, text: String, since: i64) {
    let why = if now() - since > STALE {
        core.unreachable(pty)
    } else {
        match core.engine.submit(pty, &text).await {
            Ok(Submitted::Sent) => return,
            Ok(Submitted::Pasted) => leitung::Msg::with("remote.errPasted", "name", core.pc_of(pty)),
            Err(e) => e.msg,
        }
    };
    core.unsent(Unsent::prompt(pty, text, why, core));
}
/// Fügt in eine Shell ein und schickt mit Enter ab, aber erst, wenn der Text quittiert ist: Ginge er bei einem Abriss verloren und das Enter danach allein hinaus,
/// bestätigte es, was am PC gerade gefragt wird. Dasselbe, wenn das Gerät dazwischen schlief
pub async fn enter(core: &Arc<Core>, pty: &str, text: Option<String>, since: i64) {
    if now() - since > STALE {
        return core.too_late(pty, text.unwrap_or_default() + "\r");
    }
    let Some(text) = text else { return drop(core.engine.write(pty, "\r")) };
    // Geht der Text verloren, meldet ihn die Leitung ohne das Enter. Damit „Noch einmal senden“ beides schickt, hängt der Kern es dort an
    lock(&core.prompts).insert(pty.into(), text.clone());
    if !core.engine.write(pty, &text).await {
        return;
    }
    lock(&core.prompts).remove(pty);
    sleep(BREATH).await;
    if now() - since > STALE {
        return core.too_late(pty, "\r".into());
    }
    drop(core.engine.write(pty, "\r"));
}

/// Höchstens eine Antwort zugleich. Fallen lassen gibt den Weg wieder frei
struct Busy(Arc<AtomicBool>);
impl Busy {
    fn take(b: &Arc<AtomicBool>) -> Option<Self> {
        (!b.swap(true, Relaxed)).then(|| Busy(b.clone()))
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}
pub struct Answer {
    text: String,
    /// Das Bild, auf das der Mensch dabei sah. None = es war schon da nicht aktuell
    view: Option<u64>,
    /// Die Frage, wie sie dabei in der Liste stand (`Core::asks`)
    asked: Option<Option<i64>>,
    /// Und ihre Marke (`Engine::asked`): Hat inzwischen jemand anderes geantwortet, weiß es nur der PC
    mark: String,
    // Vor `tell`: Wer das Ergebnis hat, darf gleich wieder antworten
    busy: Busy,
    tell: oneshot::Sender<bool>,
}
/// Eine Antwort gilt der Frage, die der Mensch vor sich hat. Darum geht sie nur hinaus, solange dieses Bild das aktuelle ist, höchstens einmal und nie später
async fn reply(core: &Arc<Core>, pty: &str, out: &Arc<Out>, a: Answer, since: i64) {
    let at = *lock(&out.pulse);
    if a.view != Some(at.view) || !at.fresh || now() - since > STALE {
        let why = if at.gone { leitung::Msg::new("remote.errRefused") } else { core.unreachable(pty) };
        return core.unsent(Unsent::answer(pty, &a.text, why, core));
    }
    // Claude arbeitet, oder es fragt inzwischen etwas anderes: Die Tasten sah der Mensch nur noch, weil die App das eben erst erfährt. Verloren geht hier nichts
    if a.asked == Some(None) || core.asks(pty) != a.asked {
        return;
    }
    let mut sent = core.engine.answer(pty, &a.text, &a.mark);
    // Eingereiht ist sie mit dem ersten Schritt. Was danach getippt wird, wartet nicht auf ihre Quittung
    let first = poll_fn(|cx| Poll::Ready(sent.as_mut().poll(cx))).await;
    let (core, pty, out) = (core.clone(), pty.to_string(), out.clone());
    rt().spawn(async move {
        let done = match first {
            Poll::Ready(r) => r,
            Poll::Pending => sent.await,
        };
        match done {
            // Ab hier ist sie ausgeführt: Kommt das neue Bild nicht mehr, ist das keine verlorene Eingabe
            Ok(when) => {
                let seen = out.drawn(&core, &pty, when, at.view, a.asked.flatten()).await;
                drop(a.busy);
                let _ = a.tell.send(seen);
            }
            Err(e) => core.unsent(Unsent::answer(&pty, &a.text, e.msg, &core)),
        }
    });
}

pub enum Op {
    Write(String),
    Answer(Answer),
    /// Einfügen, noch ohne Klammern
    Paste(String),
    /// Einfügen und abschicken, ohne Klammern und ohne Enter
    Prompt(String),
    Resize(u16, u16),
}

#[derive(uniffi::Object)]
pub struct Term {
    id: String,
    /// Mit der Uhrzeit, zu der es getippt wurde
    ops: mpsc::UnboundedSender<(i64, Op)>,
    out: Arc<Out>,
    wish: Mutex<(u16, u16)>,
    /// Angefangenes Zeichen am Ende der letzten Eingabe
    rest: Mutex<Vec<u8>>,
    core: Weak<Core>,
    hold: Mutex<Option<Hold>>,
    /// Eine Antwort ist unterwegs
    busy: Arc<AtomicBool>,
}

impl Term {
    pub fn open(id: String, resume: bool, sink: Arc<dyn TermSink>, core: &Arc<Core>) -> Arc<Self> {
        let (engine, eyes) = (core.engine.clone(), &core.eyes);
        let brackets = lock(&core.brackets).get(&id).copied().filter(|_| resume);
        let (ops, mut todo) = mpsc::unbounded_channel::<(i64, Op)>();
        let out = Arc::new(Out::new(sink, brackets));
        // Erst sichtbar, dann angehängt: Sonst gälte am PC noch die Größe dessen, der vorher hinsah
        eyes.tell(|n| n.attached.push(id.clone()));
        let hold = Mutex::new(Some(engine.attach(&id, Arc::new(Ear(out.clone())), resume)));
        let (pty, home, seen) = (id.clone(), Arc::downgrade(core), out.clone());
        rt().spawn(async move {
            while let Some((since, op)) = todo.recv().await {
                let Some(core) = home.upgrade() else { return };
                // Erst jetzt gefragt: Beim Anhängen kennt der Kern die Liste der Terminals vielleicht noch nicht
                let op = match op {
                    Op::Paste(text) => Op::Write(wrap(&text, seen.brackets(&core, &pty).await.unwrap_or(true))),
                    op => op,
                };
                match op {
                    Op::Prompt(text) if core.is_shell(&pty).await => {
                        let brackets = seen.brackets(&core, &pty).await.unwrap_or(true);
                        enter(&core, &pty, (!text.is_empty()).then(|| wrap(&text, brackets)), since).await;
                    }
                    Op::Write(text) if !text.is_empty() && now() - since > STALE => core.too_late(&pty, text),
                    Op::Write(text) | Op::Paste(text) => drop(core.engine.write(&pty, &text)),
                    Op::Prompt(text) => prompt(&core, &pty, text, since).await,
                    Op::Answer(a) => reply(&core, &pty, &seen, a, since).await,
                    Op::Resize(cols, rows) => core.engine.resize(&pty, cols, rows),
                }
            }
        });
        Arc::new(Term { id, ops, out, wish: Mutex::default(), rest: Mutex::default(), core: Arc::downgrade(core), hold, busy: Arc::default() })
    }
    fn put(&self, op: Op) {
        if self.out.open().is_some() {
            let _ = self.ops.send((now(), op));
        }
    }
    /// Als hätte das Gerät so lange (ms) geschlafen, bevor das hier an die Reihe kam
    #[cfg(test)]
    pub fn after(&self, slept: i64, op: Op) {
        let _ = self.ops.send((now() - slept, op));
    }
}
/// Steuerzeichen könnten das Einfügen beenden und den Rest abschicken; Namen und Pfade können von einem anderen PC stammen
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| matches!(c, '\t' | '\n') || !c.is_control()).collect()
}

#[uniffi::export]
impl Term {
    /// Kennung des Terminals (`Session.pty_id`)
    pub fn id(&self) -> String {
        self.id.clone()
    }
    /// Tasten, wie sie das Terminal der App liefert. Ein Zeichen darf auf zwei Aufrufe verteilt sein
    pub fn write(&self, bytes: Vec<u8>) {
        let mut rest = lock(&self.rest);
        rest.extend(bytes);
        let whole = match std::str::from_utf8(&rest) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => rest.len(),
        };
        let text = String::from_utf8_lossy(&rest[..whole]).into_owned();
        rest.drain(..whole);
        // Leer hieße am PC „Größe übernehmen“
        if !text.is_empty() {
            self.put(Op::Write(text));
        }
    }
    /// Antwort auf eine offene Frage, etwa `1`. Anders als `write` gilt sie nur dem Bild, das gerade an der Senke steht: Sie geht höchstens einmal hinaus und wird nie nachgereicht,
    /// denn nach einem Abriss kann dort eine andere Frage offen sein. Früher Getipptes überholt sie nicht.
    /// true = der PC hat sie ausgeführt, und die Sitzung wartet auf keine Antwort mehr, oder an der Senke ist die nächste Frage. Kam nichts Neues, dauert das 3 s, bei Dauerausgabe 5 s,
    /// dazu ein Hin- und Rückweg zum PC.
    /// false = nicht. Den Grund sagt `Watcher::unsent`, noch einmal senden lässt sie sich nicht. Ohne `unsent` ist sie ausgeführt, nur riss es vor dem neuen Bild ab; oder sie ging nicht
    /// hinaus, weil eine andere noch läuft oder die Sitzung gerade auf keine Antwort wartet. Nach einem Abriss bis zum nächsten `caught_up` keine weitere anbieten. `detach` hält sie nicht auf, sobald der Aufruf begonnen hat; das Ergebnis ist dann false
    pub async fn answer(&self, data: Vec<u8>) -> bool {
        // Leer hieße am PC „Größe übernehmen“
        if data.is_empty() || self.out.open().is_none() {
            return false;
        }
        let Some(busy) = Busy::take(&self.busy) else { return false };
        let core = self.core.upgrade();
        let (at, asked, mark) = (*lock(&self.out.pulse), core.as_ref().and_then(|c| c.asks(&self.id)), core.map(|c| c.engine.asked(&self.id)).unwrap_or_default());
        let (tell, told) = oneshot::channel();
        self.put(Op::Answer(Answer { text: String::from_utf8_lossy(&data).into_owned(), view: at.fresh.then_some(at.view), asked, mark, busy, tell }));
        told.await.unwrap_or(false)
    }
    /// So viele Zeilen liefen sofort los, käme `text` jetzt mit `paste`: eine je Umbruch, leere zählen mit. Was nach dem letzten Umbruch steht, wartet auf Enter und zählt nicht.
    /// 0 = nichts davon, das Programm hält Eingefügtes in der Eingabe. Ab 1 fragt die App den Menschen, bevor sie `paste` ruft.
    /// Weiß der Kern noch nicht, was dort läuft, etwa gleich nach dem Öffnen, fragt er den PC, höchstens eine Sekunde. Bleibt es offen, zählt er: Einmal zu oft fragen ist besser als ein Befehl, den niemand wollte
    pub async fn runs_at_once(&self, text: String) -> u32 {
        let Some(core) = self.core.upgrade().filter(|_| self.out.open().is_some()) else { return 0 };
        let (out, pty) = (self.out.clone(), self.id.clone());
        while_wanted(async move {
            let lines = clean(&text).matches('\n').count() as u32;
            // Ohne Umbruch läuft nirgends etwas los, dafür fragt niemand den PC
            if lines == 0 || timeout(SURE, out.brackets(&core, &pty)).await.ok().flatten() == Some(true) { 0 } else { lines }
        })
        .await
    }
    /// Fügt ein, ohne abzuschicken. Hält das Programm Eingefügtes nicht, laufen fertige Zeilen dort sofort los, siehe `runs_at_once`
    pub fn paste(&self, text: String) {
        let text = clean(&text);
        if !text.is_empty() {
            self.put(Op::Paste(text));
        }
    }
    /// Fügt ein und schickt ab. Leer schickt nur Enter. Ist bei Claude gerade eine Frage offen, geht nichts davon hinaus, und `Watcher::unsent` sagt es
    pub fn send_prompt(&self, text: String) {
        self.put(Op::Prompt(clean(text.trim_end())));
    }
    /// So viele Zeichen passen hier hinein. Gilt am PC, solange niemand anderes die Größe bestimmt
    pub fn resize(&self, cols: u16, rows: u16) {
        if !(2..=2000).contains(&cols) || !(2..=2000).contains(&rows) {
            return;
        }
        let mut wish = lock(&self.wish);
        // Jeder Wunsch bekommt eine Antwort, also nie denselben zweimal
        if *wish != (cols, rows) {
            *wish = (cols, rows);
            self.put(Op::Resize(cols, rows));
        }
    }
    /// Die Größe soll sich ab jetzt nach diesem Gerät richten. Tippen tut das auch
    pub fn take_size(&self) {
        self.put(Op::Write(String::new()));
    }
    /// Danach kommt an der Senke nichts mehr an, außer einem Aufruf, der gerade läuft. Geschieht auch, wenn die App dieses Objekt loslässt
    pub fn detach(&self) {
        // Zuerst die Senke: Fragt die Leitung danach, was hier noch lag, darf es nicht doch noch ankommen. Sie merkt sich eine Minute lang, wie weit dieses
        // Terminal war; der Bildschirm der App soll nicht so lange mit im Speicher stehen
        let Some(sink) = lock(&self.out.sink).take() else { return };
        drop(sink);
        drop(lock(&self.hold).take());
        if let Some(core) = self.core.upgrade() {
            if let Some(on) = *lock(&self.out.brackets) {
                lock(&core.brackets).insert(self.id.clone(), on);
            }
            core.eyes.tell(|n| {
                if let Some(i) = n.attached.iter().position(|x| *x == self.id) {
                    n.attached.remove(i);
                }
            });
        }
    }
}
impl Drop for Term {
    fn drop(&mut self) {
        self.detach();
    }
}

/* ---------------------------------------------------------------- Ausgabe */

struct Turn {
    last: Instant,
    /// Ende der letzten Ausgabe: Der Schalter für Einfügeklammern kann über zwei Stücke gehen
    tail: String,
}
/// Wie es um das Bild an der Senke steht
#[derive(Clone, Copy)]
struct Pulse {
    /// Es ist das, was der PC gerade zeigt, soweit die Leitung es wissen kann
    fresh: bool,
    /// Am PC gerade nicht zu haben oder zu Ende
    gone: bool,
    /// Zählt mit jedem Neuanfang
    view: u64,
    /// Wann zuletzt Ausgabe ankam
    last: Instant,
}
/// Weg zur Senke der App. Wer `turn` hält, ist dran: So bleibt die Reihenfolge, auch wenn gesammelte Ausgabe von einer anderen Aufgabe kommt
struct Out {
    /// Weg, sobald abgehängt ist
    sink: Mutex<Option<Arc<dyn TermSink>>>,
    /// Ob das Programm darin zuletzt Einfügeklammern verlangt hat. None = in der Ausgabe stand bisher nichts davon
    brackets: Mutex<Option<bool>>,
    text: Mutex<String>,
    /// Was nach dem Abhängen noch kam, gezählt wie in der Leitung. None = auch ein Neuanfang war dabei: Der Bildschirm gehört zu einem älteren Strom
    missed: Mutex<Option<u64>>,
    turn: Mutex<Turn>,
    pulse: Mutex<Pulse>,
}
impl Out {
    fn new(sink: Arc<dyn TermSink>, brackets: Option<bool>) -> Self {
        let last = Instant::now();
        Out {
            sink: Mutex::new(Some(sink)),
            brackets: Mutex::new(brackets),
            text: Mutex::default(),
            missed: Mutex::new(Some(0)),
            turn: Mutex::new(Turn { last, tail: String::new() }),
            pulse: Mutex::new(Pulse { fresh: false, gone: false, view: 0, last }),
        }
    }
    /// Ab jetzt ist das Bild nicht mehr das von eben
    fn stale(&self, gone: bool) {
        let mut p = lock(&self.pulse);
        (p.fresh, p.gone, p.view) = (false, gone, p.view + 1);
    }
    /// Noch dasselbe Bild, und jemand sieht es
    fn shows(&self, view: u64) -> bool {
        lock(&self.pulse).view == view && self.open().is_some()
    }
    /// Wartet, bis nach `since` etwas kam und dann Ruhe ist, längstens bis `end`. false = es ist nicht mehr dieses Bild
    async fn still(&self, since: Instant, end: Instant, view: u64) -> bool {
        loop {
            if !self.shows(view) {
                return false;
            }
            let p = *lock(&self.pulse);
            // Nimmt die App gerade noch etwas an, hält die Leitung vielleicht das Nächste zurück
            let calm = self.turn.try_lock().is_ok_and(|t| t.last.elapsed() >= STILL) && p.last.elapsed() >= STILL;
            let end = if p.last < since { since + SILENT } else { end };
            if Instant::now() >= end || calm && p.last >= since {
                return true;
            }
            sleep(GATHER * 2).await;
        }
    }
    /// Wartet auf das Bild, das nach einer um `when` quittierten Antwort entstand, und liefert es ab. asked: die beantwortete Frage, wie sie in der Liste stand
    async fn drawn(&self, core: &Core, pty: &str, when: Instant, view: u64, asked: Option<i64>) -> bool {
        // Das erste neue Bild sagt oft nur, dass Claude arbeitet. Ob es wieder fragt, weiß erst der Stand der Sitzung
        while asked.is_some() && core.asks(pty) == Some(asked) && when.elapsed() < TOLD && self.shows(view) {
            sleep(GATHER * 2).await;
        }
        // Es fragt nicht mehr: Damit sind auch die Tasten zum Antworten weg, bis die nächste Frage in der Liste steht. Ihr Bild kommt vor ihr an
        if asked.is_some() && core.asks(pty).flatten().is_none() {
            return self.shows(view) && self.then(|_| {});
        }
        let end = when + ENDLESS;
        if !self.still(when, end, view).await || core.engine.echo(pty).await.is_err() {
            return false;
        }
        // Stockt das Netz, ist Stille allein kein Zeichen. Was der PC bis zu dieser Frage gemalt hat, kam vor ihrer Antwort an, vielleicht eben erst
        let last = lock(&self.pulse).last;
        self.still(last, end.max(Instant::now() + STILL * 3), view).await && self.then(|_| {})
    }
    fn open(&self) -> Option<Arc<dyn TermSink>> {
        lock(&self.sink).clone()
    }
    fn miss(&self, units: u64) {
        if let Some(n) = &mut *lock(&self.missed) {
            *n += units;
        }
    }
    /// Ob Eingefügtes Klammern bekommt. Claude verlangt sie nur beim Start, und das kann aus dem Verlauf schon hinausgelaufen sein. Eine Shell verlangt sie bei jeder Eingabezeile neu
    /// oder, wie PowerShell, nie. None = niemand weiß, was dort läuft
    async fn brackets(&self, core: &Core, pty: &str) -> Option<bool> {
        let told = *lock(&self.brackets);
        match told {
            Some(on) => Some(on),
            None => core.shell(pty).await.map(|shell| !shell),
        }
    }
    /// Ohne Senke bleibt der Text liegen: Die Leitung fragt danach und schickt ihn beim nächsten Anhängen noch einmal
    fn flush(&self, turn: &mut Turn) {
        let Some(sink) = self.open() else { return };
        let text = std::mem::take(&mut *lock(&self.text));
        if text.is_empty() {
            return;
        }
        let all = std::mem::take(&mut turn.tail) + &text;
        let (on, off) = (all.rfind("\x1b[?2004h"), all.rfind("\x1b[?2004l"));
        if on.is_some() || off.is_some() {
            *lock(&self.brackets) = Some(on > off);
        }
        // Neu angelegt, nicht gekürzt: Sonst hielte der kleine Rest den Platz für alles fest
        turn.tail = all[all.char_indices().rev().nth(6).map_or(0, |x| x.0)..].to_string();
        drop(all);
        // Unter keiner Sperre, die das Abhängen braucht: Die App darf es aus der Senke heraus tun
        shield(|| sink.data(text.into_bytes()));
        turn.last = Instant::now();
    }
    /// Erst was noch wartet, dann das hier. false = es kam nicht mehr an
    fn then(&self, f: impl FnOnce(&dyn TermSink)) -> bool {
        block_in_place(|| {
            let mut turn = lock(&self.turn);
            self.flush(&mut turn);
            let sink = self.open();
            if let Some(s) = &sink {
                shield(|| f(&**s));
            }
            sink.is_some()
        })
    }
}
/// Dieselben Bytes wie am PC, dort fügt xterm.js ein: jeder Umbruch als `\r`, auch zwischen den Klammern. `\n` heißt in der PowerShell „Zeile darüber“
fn wrap(text: &str, brackets: bool) -> String {
    let text = text.replace('\n', "\r");
    if brackets { format!("\x1b[200~{text}{PASTED}") } else { text }
}
fn units(text: &str) -> u64 {
    text.chars().map(|c| c.len_utf16() as u64).sum()
}
/// Das Ohr an der Leitung; eigener Typ, weil die Verzögerung einen Arc braucht
struct Ear(Arc<Out>);
impl leitung::TermSink for Ear {
    fn reset(&self) {
        self.0.stale(false);
        // Was noch niemand gesehen hat, kommt gleich noch einmal
        lock(&self.0.text).clear();
        if !self.0.then(|s| s.reset()) {
            *lock(&self.0.missed) = None;
        }
    }
    fn data(&self, text: &str) {
        lock(&self.0.pulse).last = Instant::now();
        if self.0.open().is_none() {
            return self.0.miss(units(text));
        }
        let held = {
            let mut t = lock(&self.0.text);
            t.push_str(text);
            t.len()
        };
        // Schon etwas unterwegs: Der, der wartet, nimmt es mit
        if held > text.len() && held < CHUNK {
            return;
        }
        let out = self.0.clone();
        if held >= CHUNK {
            // Hier wartet die Leitung mit: So bremst eine App, die nicht nachkommt, den PC statt den Speicher zu füllen
            out.then(|_| {});
            return;
        }
        rt().spawn(async move {
            // Nach einer Pause sofort, damit das Echo beim Tippen nicht hinkt; im Schwall gesammelt
            let quiet = out.turn.try_lock().map_or(Duration::ZERO, |t| t.last.elapsed());
            if quiet < GATHER * 4 {
                sleep(GATHER).await;
            }
            out.then(|_| {});
        });
    }
    fn resumed(&self) {
        self.0.stale(false);
        self.0.then(|s| s.resumed());
    }
    fn caught_up(&self) {
        self.0.then(|s| s.caught_up());
        lock(&self.0.pulse).fresh = true;
    }
    fn size(&self, cols: u16, rows: u16, mine: bool, by: &str) {
        if !self.0.then(|s| s.size(cols, rows, mine, if mine { String::new() } else { by.to_string() })) {
            self.0.miss(1);
        }
    }
    fn ended(&self, code: i64) {
        self.0.stale(true);
        self.0.then(|s| s.ended(code.clamp(i32::MIN.into(), i32::MAX.into()) as i32));
    }
    fn away(&self) {
        self.0.stale(true);
        self.0.then(|s| s.away());
    }
    fn unseen(&self) -> Option<u64> {
        // Wer noch dran ist, liefert zu Ende, bevor der nächste Zuschauer beginnt. Hängt noch jemand daran, bekommt er den Rest
        block_in_place(|| {
            self.0.flush(&mut lock(&self.0.turn));
            let held = units(&std::mem::take(&mut *lock(&self.0.text)));
            lock(&self.0.missed).map(|n| n + held)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leitung::TermSink as _;
    #[derive(Default)]
    struct Page(Mutex<String>);
    impl TermSink for Page {
        fn reset(&self) {
            lock(&self.0).clear();
        }
        fn resumed(&self) {}
        fn caught_up(&self) {}
        fn data(&self, bytes: Vec<u8>) {
            lock(&self.0).push_str(&String::from_utf8(bytes).unwrap());
        }
        fn size(&self, _: u16, _: u16, _: bool, _: String) {}
        fn ended(&self, _: i32) {}
        fn away(&self) {}
    }
    fn ear() -> (Ear, Arc<Page>) {
        let page = Arc::new(Page::default());
        (Ear(Arc::new(Out::new(page.clone(), None))), page)
    }
    /// Was die App beim Abhängen noch nicht hatte, nennt der Kern der Leitung auf das Zeichen genau, in UTF-16
    #[tokio::test(flavor = "multi_thread")]
    async fn nichts_verschwindet_beim_abhaengen() {
        let (ear, page) = ear();
        ear.reset();
        ear.data("eins");
        ear.size(80, 24, true, "");
        // Im Schwall gesammelt: noch nicht bei der App
        ear.data("zwei🙂");
        lock(&ear.0.sink).take();
        assert_eq!((lock(&page.0).as_str(), ear.0.text.lock().unwrap().as_str()), ("eins", "zwei🙂"));
        // Die Leitung war noch mitten drin
        ear.data("dreiä");
        ear.size(60, 20, true, "");
        assert_eq!(ear.unseen(), Some(6 + 5 + 1));
        sleep(GATHER * 4).await;
        assert_eq!(lock(&page.0).as_str(), "eins", "kommt nicht doch noch");
    }
    /// Hängt noch jemand daran, bekommt er den Rest, und gezählt wird nichts
    #[tokio::test(flavor = "multi_thread")]
    async fn wer_noch_zusieht_bekommt_den_rest() {
        let (ear, page) = ear();
        ear.data("eins");
        ear.data("zwei");
        assert_eq!((ear.unseen(), lock(&page.0).as_str()), (Some(0), "einszwei"));
    }
    /// Kam ein Neuanfang nicht mehr an, passt der Bildschirm zu keiner Stelle des neuen Stroms
    #[tokio::test(flavor = "multi_thread")]
    async fn verpasster_neuanfang() {
        let (ear, _) = ear();
        ear.data("eins");
        lock(&ear.0.sink).take();
        ear.reset();
        ear.data("neu");
        assert_eq!(ear.unseen(), None);
    }
}
