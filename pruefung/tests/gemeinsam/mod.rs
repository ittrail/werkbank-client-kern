//! Was alle Gegenproben brauchen: die Gegenseite aus TypeScript, ein Handy davor und Warten auf etwas.
#![allow(dead_code, reason = "jede Prüfung nimmt sich, was sie braucht")]
use std::{collections::HashMap, future::Future, io::{BufRead, BufReader, Write}, path::PathBuf, process::{Child, ChildStdin, Command, Stdio}, sync::{Arc, Mutex, atomic::{AtomicU64, AtomicUsize, Ordering}}, time::{Duration, Instant}};

use serde_json::{Value, json};
use tokio::sync::oneshot;
use werkbank_leitung::*;

/* ---------------------------------------------------------------- Gegenseite */

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<std::result::Result<Value, String>>>>>;
pub struct Other { child: Child, stdin: Mutex<Option<ChildStdin>>, waiting: Waiting, count: AtomicU64 }
impl Other {
    pub fn start() -> Self {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/gegenseite.mjs");
        assert!(script.exists(), "erst `node pruefung/bauen.mjs`");
        let mut child = Command::new("node").arg("--max-old-space-size=600").arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("node");
        let (stdin, out, waiting) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), Waiting::default());
        let w = waiting.clone();
        std::thread::spawn(move || for l in BufReader::new(out).lines().map_while(|l| l.ok()) {
            let Ok(mut v) = serde_json::from_str::<Value>(&l) else { continue };
            let Some(tx) = v["n"].as_u64().and_then(|n| w.lock().unwrap().remove(&n)) else { continue };
            let _ = tx.send(match v["e"].as_str() { Some(e) => Err(e.to_owned()), None => Ok(v["v"].take()) });
        });
        Self { child, stdin: Mutex::new(Some(stdin)), waiting, count: AtomicU64::new(0) }
    }
    /// Führt drüben ein Stück JavaScript aus. `w` hält das Werkzeug, `w.x` kann man sich merken
    pub async fn js(&self, js: impl Into<String>) -> Value {
        let (n, js, (tx, rx)) = (self.count.fetch_add(1, Ordering::Relaxed), js.into(), oneshot::channel());
        self.waiting.lock().unwrap().insert(n, tx);
        writeln!(self.stdin.lock().unwrap().as_mut().unwrap(), "{}", json!({ "n": n, "js": js })).unwrap();
        match tokio::time::timeout(Duration::from_secs(120), rx).await { Ok(Ok(Ok(v))) => v, Ok(Ok(Err(e))) => panic!("drüben: {e}\n{js}"), _ => panic!("drüben keine Antwort\n{js}") }
    }
}
/// Schließt nur stdin: Dann räumt die Gegenseite ihre Proxys und Ordner selbst weg
impl Drop for Other { fn drop(&mut self) { *self.stdin.lock().unwrap() = None; let _ = self.child.wait(); } }

/* ---------------------------------------------------------------- Handy */

#[derive(Default)]
pub struct Seen { pub changes: AtomicUsize, pub messages: Mutex<Vec<String>>, pub terms: Mutex<Vec<TermInfo>>, pub exits: Mutex<Vec<TermExit>>, pub unsent: Mutex<Vec<Unsent>>, /** Kurznamen der Terminals, die es drüben zuletzt gab */ pub list: Mutex<Vec<String>> }
impl Events for Seen {
    fn changed(&self) { self.changes.fetch_add(1, Ordering::Relaxed); }
    fn message(&self, _kind: MessageKind, text: Msg) { self.messages.lock().unwrap().push(text.key().to_owned()); }
    fn term(&self, t: TermInfo) { self.terms.lock().unwrap().push(t); }
    fn exit(&self, e: TermExit) { self.exits.lock().unwrap().push(e); }
    fn terms(&self, _peer: &str, all: Vec<TermInfo>) { *self.list.lock().unwrap() = all.into_iter().filter(|t| !t.exited).map(|t| bare(&t.id).to_owned()).collect(); }
    fn unsent(&self, lost: Unsent) { self.message(MessageKind::Error, lost.why.clone()); self.unsent.lock().unwrap().push(lost); }
}
impl Seen {
    pub fn said(&self, key: &str) -> bool { self.messages.lock().unwrap().iter().any(|m| m == key) }
    /// Was als nicht angekommen gemeldet wurde, und die Gründe dafür
    pub fn lost(&self) -> (String, Vec<String>) { let all = self.unsent.lock().unwrap(); let mut why: Vec<_> = all.iter().map(|u| u.why.key().to_owned()).collect(); why.dedup(); (all.iter().map(|u| &*u.text).collect(), why) }
}

pub struct Phone { pub hub: Hub, pub seen: Arc<Seen>, pub dir: PathBuf, key: Arc<SoftKey>, standard: Standard }
static SERIAL: AtomicU64 = AtomicU64::new(0);
/// Prozessnummern kommen wieder: Was ein früherer Lauf liegen ließ, brächte dessen Gegenstellen mit
pub fn folder() -> PathBuf { let d = std::env::temp_dir().join(format!("wb-handy-{}-{}", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed))); let _ = std::fs::remove_dir_all(&d); d }
/// Kein Test hat mit dem laufenden Standardproxy zu tun
pub fn nowhere() -> Standard { Standard { proxy: "https://proxy.invalid".into(), code: "Offen-fuer-alle-1".into() } }
/// Kein äußeres TLS: Der Proxy der Gegenprobe läuft auf 127.0.0.1. Dass niemand die Stammzertifikate anfasst, stellt diese Einstellung sicher
fn no_tls() -> Arc<rustls::ClientConfig> { trusting(rustls::RootCertStore::empty()) }
pub fn trusting(roots: rustls::RootCertStore) -> Arc<rustls::ClientConfig> {
    #[expect(deprecated)]
    let p = Arc::new(rustls::crypto::ring::default_provider());
    Arc::new(rustls::ClientConfig::builder_with_provider(p).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth())
}
impl Phone {
    /// Der Schlüssel braucht 60 ms je Unterschrift, wie ein Sicherheitsspeicher
    pub fn new() -> Self { Self::with(Some(no_tls())) }
    pub fn with(tls: Option<Arc<rustls::ClientConfig>>) -> Self { Self::open(folder(), Arc::new(SoftKey::new(Duration::from_millis(60))), tls, nowhere()) }
    /// Bringt für diesen Proxy einen Zugangscode mit
    pub fn knowing(proxy: &str, code: &str) -> Self { Self::open(folder(), Arc::new(SoftKey::new(Duration::from_millis(60))), Some(no_tls()), Standard { proxy: proxy.into(), code: code.into() }) }
    fn open(dir: PathBuf, key: Arc<SoftKey>, tls: Option<Arc<rustls::ClientConfig>>, standard: Standard) -> Self {
        let seen = Arc::new(Seen::default());
        let hub = Hub::new(Options {
            dir: dir.clone(), vault_key: [7; 32], device_name: "Handy".into(), signer: key.clone(), events: seen.clone(), runtime: tokio::runtime::Handle::current(), tls,
            times: Times { first: Duration::from_millis(40), max: Duration::from_millis(400), ..Times::default() }, standard: standard.clone(),
        }).unwrap_or_else(|e| panic!("{e}"));
        hub.start();
        Self { hub, seen, dir, key, standard }
    }
    /// Beendet die App und startet sie neu
    pub fn restart(self) -> Self { let s = self.standard.clone(); self.update(s) }
    /// Dasselbe nach einer Aktualisierung, die einen anderen Code mitbringt
    pub fn update(mut self, standard: Standard) -> Self { let (dir, key) = (std::mem::take(&mut self.dir), self.key.clone()); self.hub.close(); drop(self); Self::open(dir, key, Some(no_tls()), standard) }
    /// Koppelt mit `w.<pc>` und bestätigt auf beiden Seiten
    pub async fn pair(&self, other: &Other, pc: &str, share: &str) {
        let pairs = || self.hub.peers().iter().map(|p| (p.id.clone(), p.since)).collect::<Vec<_>>();
        let had = pairs();
        self.join(other, pc, share).await;
        self.hub.confirm(true);
        other.js(format!("w.{pc}.hub.confirm(true)")).await;
        until("gekoppelt", async || self.hub.pairing().is_none() && !pairs().is_empty() && pairs() != had).await;
    }
    /// Bis auf beiden Seiten dieselben Ziffern stehen. Liefert den Link
    pub async fn join(&self, other: &Other, pc: &str, share: &str) -> String {
        let link = other.js(format!("const r = await w.{pc}.hub.invite({share}); if (!r.ok) throw new Error(JSON.stringify(r.error)); return r.link;")).await.as_str().unwrap().to_owned();
        ok(self.hub.join(&link).await);
        let p = self.hub.pairing().unwrap();
        assert_eq!(p.step, PairStep::Compare);
        until("Ziffern drüben", async || other.js(format!("return w.{pc}.hub.state().pairing?.code ?? ''")).await == p.code.as_str()).await;
        link
    }
    pub fn status(&self) -> PeerStatus { self.hub.peers()[0].status }
    pub async fn connected(&self) { until("verbunden", async || self.hub.peers().first().is_some_and(|p| p.status == PeerStatus::Connected)).await; }
    /// Nach einem Abriss steht noch eine Schonfrist lang „verbunden“ da. Dass wirklich wieder eine Leitung steht, zeigt erst ein Aufruf
    pub async fn works(&self) { until("Aufruf geht", async || self.hub.call("folders", serde_json::json!([{ "peerId": self.hub.peers()[0].id }, ""])).await.is_ok()).await; }
}
impl Drop for Phone { fn drop(&mut self) { self.hub.close(); if !self.dir.as_os_str().is_empty() { let _ = std::fs::remove_dir_all(&self.dir); } } }

/// Ein Terminal beim Zusehen
#[derive(Default)]
pub struct Screen { pub text: Mutex<String>, pub resets: AtomicUsize, pub resumes: AtomicUsize, pub sizes: Mutex<Vec<(u16, u16, bool)>>, /** wie viel jeweils da war, als der Verlauf zu Ende war */ pub caught: Mutex<Vec<String>>, pub end: Mutex<Option<i64>>, pub aways: AtomicUsize, pub slow: Mutex<Option<Duration>> }
impl TermSink for Screen {
    fn reset(&self) { self.resets.fetch_add(1, Ordering::Relaxed); self.text.lock().unwrap().clear(); }
    fn data(&self, text: &str) { if let Some(d) = *self.slow.lock().unwrap() { std::thread::sleep(d); } self.text.lock().unwrap().push_str(text); }
    fn size(&self, cols: u16, rows: u16, mine: bool, _by: &str) { self.sizes.lock().unwrap().push((cols, rows, mine)); }
    fn resumed(&self) { self.resumes.fetch_add(1, Ordering::Relaxed); }
    fn caught_up(&self) { let t = self.text(); self.caught.lock().unwrap().push(t); }
    fn away(&self) { self.aways.fetch_add(1, Ordering::Relaxed); }
    fn ended(&self, code: i64) { *self.end.lock().unwrap() = Some(code); }
}
impl Screen { pub fn text(&self) -> String { self.text.lock().unwrap().clone() } }

/* ---------------------------------------------------------------- Kleinkram */

#[track_caller]
pub fn ok<T>(r: Result<T>) -> T { r.unwrap_or_else(|e| panic!("{e}: {:?}", e.msg)) }
#[track_caller]
pub fn fails<T>(r: Result<T>) -> String { match r { Ok(_) => panic!("hätte scheitern müssen"), Err(e) => e.msg.key().to_owned() } }
pub async fn until<F: Future<Output = bool>>(what: &str, mut ok: impl FnMut() -> F) {
    let end = Instant::now() + Duration::from_secs(25);
    while !ok().await { assert!(Instant::now() < end, "nicht eingetreten: {what}"); tokio::time::sleep(Duration::from_millis(10)).await; }
}
pub async fn wait(ms: u64) { tokio::time::sleep(Duration::from_millis(ms)).await; }
