//! Zwei Dinge auf 127.0.0.1: Medien für Player und Webansicht, und Tunnel zu laufenden Web-Apps. Gegenstück zu `files.ts`.
//! Auf diesem Gerät erreichen auch andere Apps und jede Webseite im Browser 127.0.0.1. Medien schützt ein Zufallswert je Datei, Web-Apps der Vergleich
//! von Host und Herkunft bei jeder Anfrage: Eine Verbindung trägt genau eine. Beides gibt es nur, solange es gebraucht wird.
use crate::{
    engine::{Body, Engine, Pipe},
    rt::{Fut, Leash},
    say::*,
    term::lock,
    types::{Fail, Rights},
};
use leitung::{FileKind, State};
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWrite, AsyncWriteExt, Interest, copy, copy_bidirectional, sink},
    net::{TcpListener, TcpStream, tcp::ReadHalf},
    task::JoinSet,
    time::{sleep, timeout},
};

/// Seiten von einem PC sind fremder Inhalt: Eigene Skripte dürfen zeichnen, aber nichts laden und nichts verschicken
const HTML_RULES: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'; frame-ancestors 'none'; sandbox allow-scripts";
/// So viele Adressen gelten zugleich
const PAGES: usize = 300;
const HEAD: usize = 64 * 1024;
/// So viel vom Ende einer Anfrage wartet, bis klar ist, dass der Browser noch da ist
const LAST: u64 = 16 * 1024;

struct Page {
    kind: FileKind,
    id: String,
    rel: Option<String>,
    html: bool,
}
type Pages = Arc<Mutex<HashMap<String, Arc<Page>>>>;
/// Je Projekt und Port drüben: Port hier und wer dort lauscht
type Open = HashMap<(String, u16), (u16, Option<Leash<()>>)>;
#[derive(Default)]
struct Inner {
    /// Der Port bleibt über Unterbrechungen derselbe, sonst wären ausgegebene Adressen tot
    port: u16,
    media: Option<Leash<()>>,
    order: VecDeque<(String, String)>,
    apps: Open,
    /// Zwischen `pause` und `revive` bleibt alles zu, auch wenn sich der Stand ändert
    asleep: bool,
}
pub struct Local {
    engine: Arc<dyn Engine>,
    pages: Pages,
    inner: Mutex<Inner>,
}

/// Lauscht, am liebsten auf dem genannten Port
fn listen(port: u16) -> std::io::Result<(TcpListener, u16)> {
    let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).or_else(|_| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?;
    l.set_nonblocking(true)?;
    let port = l.local_addr()?.port();
    Ok((TcpListener::from_std(l)?, port))
}
/// Nimmt Verbindungen an, bis der Wert fällt; dann enden auch die laufenden
fn serve<F: Future<Output = ()> + Send + 'static>(l: TcpListener, each: impl Fn(TcpStream) -> F + Send + 'static) -> Leash<()> {
    Leash(tokio::spawn(async move {
        let mut all = JoinSet::new();
        loop {
            tokio::select! {
                got = l.accept() => match got {
                    Ok((c, _)) => {
                        let _ = c.set_nodelay(true);
                        all.spawn(each(c));
                    }
                    // Etwa zu viele offene Dateien: kurz warten statt im Kreis zu laufen
                    Err(_) => sleep(Duration::from_millis(100)).await,
                },
                Some(_) = all.join_next() => {}
            }
        }
    }))
}
/// Liest bis zum Ende des Kopfes. None = keiner gekommen oder zu lang
async fn head(c: &mut TcpStream) -> Option<(Vec<u8>, usize)> {
    let mut buf = Vec::with_capacity(2048);
    loop {
        if c.read_buf(&mut buf).await.ok()? == 0 {
            return None;
        }
        if buf[0] == 0x16 {
            return Some((buf, 0));
        }
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Some((buf, i));
        }
        if buf.len() > HEAD {
            return None;
        }
    }
}
/// Alle Werte dieses Kopffeldes
fn field<'a>(head: &'a str, name: &str) -> Vec<&'a str> {
    head.split("\r\n").skip(1).filter_map(|l| l.split_once(':')).filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim_matches([' ', '\t'])).collect()
}
/// Kommt die Anfrage von einer Seite, die über genau diese Adresse geladen wurde, oder hat jemand sie aufgerufen? Webseiten im Browser könnten sonst mitreden
fn own(head: &str, port: u16) -> bool {
    let here = |v: &str| v.eq_ignore_ascii_case(&format!("127.0.0.1:{port}")) || v.eq_ignore_ascii_case(&format!("localhost:{port}"));
    let first = |name| field(head, name).first().map(|v| v.to_ascii_lowercase()).unwrap_or_default();
    let (host, site) = (field(head, "host"), first("sec-fetch-site"));
    host.len() == 1
        && here(host[0])
        && (site != "cross-site" || first("sec-fetch-mode") == "navigate")
        && field(head, "origin").iter().all(|o| here(o.trim_start_matches("http://").trim_start_matches("https://")) || (*o == "null" && site == "same-origin"))
}

/// Byte zu Zeichen und zurück, ohne dass etwas verloren geht: Geprüft und weitergereicht wird damit dasselbe
fn text(head: &[u8]) -> String {
    head.iter().map(|b| char::from(*b)).collect()
}
struct Request {
    /// Kopf, wie er weitergeht, samt Leerzeile
    head: Vec<u8>,
    /// So viel Inhalt gehört dazu
    body: u64,
    /// Der Browser will daraus einen WebSocket machen
    socket: bool,
}
/// Aus dem Kopf wird eine Anfrage, nach der die Verbindung endet, außer beim Wechsel zu WebSocket. Browser halten Verbindungen offen, und auf einer
/// offenen käme die nächste Anfrage, auch die einer fremden Seite, ungeprüft durch. Was zwei Programme verschieden lesen könnten, geht nicht weiter
fn single(head: &str) -> Result<Request, &'static str> {
    const BAD: &str = "400 Bad Request";
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    if head.replace("\r\n", "").contains(['\r', '\n', '\0']) || first.split(' ').count() != 3 || !(first.ends_with(" HTTP/1.1") || first.ends_with(" HTTP/1.0")) {
        return Err(BAD);
    }
    let (mut out, mut length, mut upgrade, mut wants) = (format!("{first}\r\n"), None, Vec::new(), String::new());
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(BAD)?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
            return Err(BAD);
        }
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            // Browser nennen die Länge immer; Stücke zu zählen wäre eine zweite Stelle, an der sich zwei Programme uneins sein können
            "transfer-encoding" => return Err("411 Length Required"),
            "content-length" if length.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) => return Err(BAD),
            "content-length" => length = Some(value.parse::<u64>().map_err(|_| BAD)?),
            // Was hier mit der Verbindung geschieht, entscheidet nicht der Absender
            "upgrade" => {
                upgrade.push(value.to_ascii_lowercase());
                continue;
            }
            "connection" => {
                wants += &format!("{},", value.to_ascii_lowercase());
                continue;
            }
            "keep-alive" | "proxy-connection" => continue,
            _ => {}
        }
        out += line;
        out += "\r\n";
    }
    let body = length.unwrap_or(0);
    let socket = first.starts_with("GET ") && body == 0 && upgrade == ["websocket"] && wants.split(',').any(|w| w.trim() == "upgrade");
    out += if socket { "Upgrade: websocket\r\nConnection: Upgrade\r\n\r\n" } else { "Connection: close\r\n\r\n" };
    Ok(Request { head: out.chars().map(|c| c as u8).collect(), body, socket })
}

impl Local {
    pub fn new(engine: Arc<dyn Engine>) -> Self {
        Local { engine, pages: Pages::default(), inner: Mutex::default() }
    }

    /* ------------------------------------------------------------ Medien */

    pub fn media_url(&self, kind: FileKind, id: String, rel: Option<String>, name: &str, html: bool) -> String {
        let mut x = lock(&self.inner);
        self.open_media(&mut x);
        let key = format!("{kind:?}\n{id}\n{}", rel.as_deref().unwrap_or_default());
        let token = match x.order.iter().position(|o| o.0 == key) {
            Some(i) => x.order.remove(i).expect("eben gefunden").1,
            None => {
                let token = crate::random_hex(24);
                lock(&self.pages).insert(token.clone(), Arc::new(Page { kind, id, rel, html }));
                token
            }
        };
        x.order.push_back((key, token.clone()));
        while x.order.len() > PAGES {
            if let Some((_, old)) = x.order.pop_front() {
                lock(&self.pages).remove(&old);
            }
        }
        // Der Name steht nur da, weil Player nach der Endung gehen
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
        format!("http://127.0.0.1:{}/{token}/{}", x.port, escape(name))
    }
    fn open_media(&self, x: &mut Inner) {
        if x.media.is_some() {
            return;
        }
        // Ohne freien Port auf dem Gerät läuft auch sonst nichts mehr; der Player meldet dann, dass er nichts bekommt
        let Ok((l, port)) = listen(x.port) else { return };
        let (engine, pages) = (self.engine.clone(), self.pages.clone());
        if port != x.port {
            // Auf dem alten Port lauscht jetzt jemand anderes und hört, was die App noch unter den alten Adressen fragt. Deren Zufallswerte öffnen hier nichts mehr
            x.order.clear();
            lock(&self.pages).clear();
        }
        x.port = port;
        x.media = Some(serve(l, move |c| answer(c, port, engine.clone(), pages.clone())));
    }

    /* ------------------------------------------------------------ Web-Apps */

    pub async fn app_url(&self, project: &str, url: &str, rights: &Rights) -> Result<String, Fail> {
        let Some((scheme, host, port, rest)) = split(url) else { return Ok(url.into()) };
        if !matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]") {
            return Ok(url.into());
        }
        if !rights.work {
            return Err(rights.why.clone().unwrap_or_else(|| say("remote.errRight")).into());
        }
        if !self.engine.state().apps.iter().any(|a| a.port == port && leitung::peer_of(&a.id) == leitung::peer_of(project)) {
            return Err(fail("remote.errAppGone"));
        }
        let here = self.open_app(&mut lock(&self.inner), project, port).ok_or_else(|| fail("remote.errFailed"))?;
        Ok(format!("{scheme}://127.0.0.1:{here}{rest}"))
    }
    fn open_app(&self, x: &mut Inner, project: &str, port: u16) -> Option<u16> {
        let slot = x.apps.entry((project.into(), port)).or_default();
        if slot.1.is_none() {
            let (l, here) = listen(slot.0).ok()?;
            let (engine, project) = (self.engine.clone(), project.to_string());
            *slot = (here, Some(serve(l, move |c| tunnel(c, here, engine.clone(), project.clone(), port))));
        }
        Some(slot.0)
    }
    /// Nur was drüben noch läuft, bleibt offen. Was schon einmal offen war und wieder läuft, geht wieder auf: Nach ein paar Sekunden ohne Netz
    /// verschwindet jede Web-App aus dem Stand, und die Seite in der App kennt nur die alte Adresse
    pub fn keep(&self, state: &State) {
        let mut x = lock(&self.inner);
        for (project, port) in x.apps.keys().cloned().collect::<Vec<_>>() {
            if !state.apps.iter().any(|a| a.port == port && leitung::peer_of(&a.id) == leitung::peer_of(&project)) {
                x.apps.entry((project, port)).and_modify(|slot| slot.1 = None);
            } else if !x.asleep {
                self.open_app(&mut x, &project, port);
            }
        }
    }
    pub fn close_apps(&self) {
        lock(&self.inner).apps.clear();
    }

    /* ------------------------------------------------------------ Leben */

    /// iOS nimmt einer schlafenden App ihre Ports weg. Besser selbst zumachen und danach dieselben wieder öffnen
    pub fn pause(&self) {
        let mut x = lock(&self.inner);
        x.asleep = true;
        x.media = None;
        x.apps.values_mut().for_each(|a| a.1 = None);
    }
    pub fn revive(&self) {
        let mut x = lock(&self.inner);
        x.asleep = false;
        if x.port != 0 {
            self.open_media(&mut x);
        }
        for (project, port) in x.apps.keys().cloned().collect::<Vec<_>>() {
            self.open_app(&mut x, &project, port);
        }
    }
    pub fn close(&self) {
        *lock(&self.inner) = Inner::default();
        lock(&self.pages).clear();
    }
}

/// Schema, Host, Port und alles danach
fn split(url: &str) -> Option<(&str, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let usual = if scheme.eq_ignore_ascii_case("http") { 80 } else if scheme.eq_ignore_ascii_case("https") { 443 } else { return None };
    let (at, rest) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    match at.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => Some((scheme, host, port.parse().ok()?, rest)),
        _ => Some((scheme, at, usual, rest)),
    }
}
fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

async fn tunnel(mut c: TcpStream, here: u16, engine: Arc<dyn Engine>, project: String, port: u16) {
    let Ok(Some((begin, end))) = timeout(Duration::from_secs(60), head(&mut c)).await else { return };
    // 0x16 = TLS: Dort steht der Host erst im Verschlüsselten, und eine fremde Seite scheitert am Zertifikat
    if begin[0] == 0x16 {
        let Some(mut far) = reach(&c, engine.tcp(project, port)).await else { return };
        if far.write_all(&begin).await.is_ok() {
            let _ = copy_bidirectional(&mut c, &mut far).await;
        }
        return;
    }
    let (head, rest) = (text(&begin[..end]), &begin[end + 4..]);
    let asked = if own(&head, here) { single(&head) } else { Err("403 Forbidden") };
    let asked = match asked {
        // Schon mehr da, als zu dieser Anfrage gehört: Dahinter steckt eine zweite
        Ok(q) if rest.len() as u64 > q.body => Err("400 Bad Request"),
        x => x,
    };
    let q = match asked {
        Ok(q) => q,
        Err(status) => {
            let _ = c.write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").as_bytes()).await;
            return;
        }
    };
    let Some(mut far) = reach(&c, engine.tcp(project, port)).await else { return };
    if far.write_all(&[&q.head, rest].concat()).await.is_err() {
        return;
    }
    if q.socket {
        // Erst wenn der Server wirklich umschaltet, gehört die Leitung den beiden. Bis dahin hat der Browser nichts zu sagen
        let (mut said, mut early) = (Vec::with_capacity(4096), [0]);
        tokio::select! {
            _ = c.peek(&mut early) => return,
            () = async { while said.len() < 12 && far.read_buf(&mut said).await.is_ok_and(|n| n > 0) {} } => {}
        }
        if c.write_all(&said).await.is_err() {
            return;
        }
        if said.starts_with(b"HTTP/1.1 101") {
            let _ = copy_bidirectional(&mut c, &mut far).await;
            return;
        }
    }
    once(c, far, q.body - rest.len() as u64).await;
}
/// Hat der Browser aufgelegt? Der Zustand des Anschlusses zeigt das auch hinter Inhalt, den noch niemand gelesen hat
async fn hung_up(c: &TcpStream) {
    while c.ready(Interest::READABLE).await.is_ok_and(|r| !r.is_read_closed()) {
        sleep(Duration::from_millis(50)).await;
    }
}
/// Wartet auf die Leitung, aber nicht länger als der Browser: Was er während einer Unterbrechung aufgegeben hat, ginge sonst nach dem Wiederverbinden doch noch hinaus
async fn reach(c: &TcpStream, far: Fut<leitung::Result<Box<dyn Pipe>>>) -> Option<Box<dyn Pipe>> {
    let far = tokio::select! { () = hung_up(c) => return None, far = far => far.ok()? };
    // Beides im selben Augenblick, oder aufgelegt seit dem letzten Blick
    timeout(Duration::ZERO, hung_up(c)).await.is_err().then_some(far)
}
/// Der Rest des Inhalts. Falsch, wenn der Browser vorher auflegt.
/// Füllt der Inhalt den Anschluss ganz, ist das Ende erst zu sehen, wenn alles davor gelesen ist. Darum geht das letzte Stück erst hinüber, wenn der Browser dann noch da ist: Ohne es führt drüben niemand die Anfrage aus
async fn body(from: &mut ReadHalf<'_>, there: &mut (impl AsyncWrite + Unpin), left: u64) -> std::io::Result<bool> {
    let mut last = vec![0; left.min(LAST) as usize];
    let before = left - last.len() as u64;
    if copy(&mut (&mut *from).take(before), there).await? < before || from.read_exact(&mut last).await.is_err() {
        return Ok(false);
    }
    // Kommt gleich dahinter noch etwas, ist es das Ende, ein Abriss oder eine zweite Anfrage: In jedem Fall Schluss
    if before > 0 && timeout(Duration::from_millis(20), from.read(&mut [0])).await.is_ok() {
        return Ok(false);
    }
    there.write_all(&last).await?;
    Ok(true)
}
/// Der Rest dieser einen Anfrage hinüber, die Antwort zurück. Schickt der Browser danach noch etwas, ist Schluss: Es wäre eine zweite, die niemand geprüft hat.
/// Legt er auf, ebenso. `far` fällt dann, ohne dass die Anfrage zu Ende wäre: Drüben ist sie damit abgebrochen und nicht etwa kürzer, und ihr Platz wird frei
async fn once(mut c: TcpStream, far: Box<dyn Pipe>, left: u64) {
    let (mut from, mut to) = c.split();
    let (mut back, mut there) = tokio::io::split(far);
    let ask = async {
        match body(&mut from, &mut there, left).await {
            Ok(false) => {}
            Ok(true) => {
                let _ = from.read(&mut [0]).await;
            }
            // Nimmt der Server nichts mehr an, hat er vielleicht schon geantwortet, etwa dass es zu viel ist
            Err(_) => {
                let _ = timeout(Duration::from_secs(5), hung_up(from.as_ref())).await;
            }
        }
    };
    let reply = async {
        let _ = copy(&mut back, &mut to).await;
        let _ = to.shutdown().await;
    };
    let whole = tokio::select! { () = ask => false, () = reply => true };
    if whole {
        // Wer schließt, bevor alles gelesen ist, reißt dem Browser die Antwort wieder weg
        let _ = timeout(Duration::from_secs(5), copy(&mut from, &mut sink())).await;
    }
}

async fn answer(mut c: TcpStream, here: u16, engine: Arc<dyn Engine>, pages: Pages) {
    let Ok(Some((begin, end))) = timeout(Duration::from_secs(10), head(&mut c)).await else { return };
    let text = String::from_utf8_lossy(&begin[..end]).into_owned();
    let mut line = text.split("\r\n").next().unwrap_or_default().split(' ');
    let (method, path) = (line.next().unwrap_or_default(), line.next().unwrap_or_default());
    // Der Vergleich des Hosts wehrt Webseiten ab, die ihren eigenen Namen auf 127.0.0.1 zeigen lassen
    let page = (field(&text, "host") == [format!("127.0.0.1:{here}")] && matches!(method, "GET" | "HEAD")).then(|| lock(&pages).get(path.split('/').nth(1).unwrap_or_default()).cloned()).flatten();
    let base = "x-content-type-options: nosniff\r\nreferrer-policy: no-referrer\r\ncache-control: no-store\r\ncross-origin-resource-policy: same-origin\r\nconnection: close\r\n";
    let Some(page) = page else {
        let _ = c.write_all(format!("HTTP/1.1 404 Not Found\r\n{base}content-length: 0\r\n\r\n").as_bytes()).await;
        return;
    };
    let range = field(&text, "range").first().map(|r| r.to_string());
    let (mut from, mut to) = c.split();
    // Ein Player, der springt, legt mitten in der Antwort auf: Dann holt hier niemand mehr weiter
    let gone = async {
        let mut b = [0u8; 256];
        while from.read(&mut b).await.is_ok_and(|n| n > 0) {}
    };
    let send = async {
        let mut f = match engine.file(page.kind, page.id.clone(), page.rel.clone(), range).await {
            Ok(f) => f,
            Err(_) => return to.write_all(format!("HTTP/1.1 502 Bad Gateway\r\n{base}content-length: 0\r\n\r\n").as_bytes()).await,
        };
        to.write_all(reply(&f, page.html, base).as_bytes()).await?;
        if method == "GET" {
            // Reißt es ab, fehlt hinten etwas: Der Player merkt es an der Länge und fragt noch einmal
            while let Ok(Some(d)) = f.chunk().await {
                to.write_all(&d).await?;
            }
        }
        to.shutdown().await
    };
    tokio::select! { () = gone => {}, _ = send => {} }
}
fn reply(f: &Body, html: bool, base: &str) -> String {
    let status = match f.status {
        206 => "206 Partial Content",
        416 => "416 Range Not Satisfiable",
        _ => "200 OK",
    };
    let mime = f.mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    // Was nicht als HTML bekannt ist, wird auch nicht so gezeigt. Eine PDF bekommt keine Regeln, mit ihnen verweigern manche Anzeigen den Dienst
    let (mime, rules) = match mime.as_str() {
        _ if html => ("text/html; charset=utf-8".to_string(), HTML_RULES),
        "application/pdf" => (mime, ""),
        "" | "text/html" | "application/xhtml+xml" | "text/xml" | "application/xml" => ("application/octet-stream".into(), "default-src 'none'; sandbox"),
        _ if !mime.bytes().all(|b| b.is_ascii_alphanumeric() || b"/+-._".contains(&b)) => ("application/octet-stream".into(), "default-src 'none'; sandbox"),
        _ => (mime, "default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    };
    let rules = if rules.is_empty() { String::new() } else { format!("content-security-policy: {rules}\r\n") };
    let range = f.range.as_deref().filter(|r| r.bytes().all(|b| (b' '..=b'~').contains(&b))).map(|r| format!("content-range: {r}\r\n")).unwrap_or_default();
    format!("HTTP/1.1 {status}\r\n{base}content-type: {mime}\r\ncontent-length: {}\r\naccept-ranges: bytes\r\n{range}{rules}\r\n", f.length)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_own_pages_come_through() {
        let h = |x: &str| own(&format!("GET / HTTP/1.1\r\n{x}"), 5000);
        assert!(h("Host: 127.0.0.1:5000") && h("host:localhost:5000") && h("Host: LOCALHOST:5000\r\nOrigin: http://localhost:5000"));
        assert!(h("Host: 127.0.0.1:5000\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate"));
        assert!(h("Host: 127.0.0.1:5000\r\nOrigin: null\r\nSec-Fetch-Site: same-origin"));
        assert!(!h("Accept: *") && !h("Host: boese.example:5000") && !h("Host: 127.0.0.1:5001") && !h("Host: 127.0.0.1:5000\r\nHost: 127.0.0.1:5000"));
        assert!(!h("Host: 127.0.0.1:5000\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors"));
        assert!(!h("Host: 127.0.0.1:5000\r\nOrigin: https://boese.example") && !h("Host: 127.0.0.1:5000\r\nOrigin: null"));
    }
    #[test]
    fn splits_addresses() {
        assert_eq!(split("http://localhost:5173/a?b#c"), Some(("http", "localhost", 5173, "/a?b#c")));
        assert_eq!(split("https://[::1]/x"), Some(("https", "[::1]", 443, "/x")));
        assert_eq!(split("http://[::1]:80?q"), Some(("http", "[::1]", 80, "?q")));
        assert_eq!(split("mailto:a@b"), None);
        assert_eq!(split("http://localhost:99999/"), None);
    }
}
