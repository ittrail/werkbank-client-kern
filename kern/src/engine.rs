//! Naht zwischen der Schnittstelle und dem, was dahinter arbeitet: die echte Leitung (`Hub`) oder die Demo mit erfundenen Daten. Alles darüber
//! (Terminals, Zwischenspeicher, Medien, Suche) ist für beide dasselbe, damit die Demo auch prüft, was die App später benutzt.
use crate::rt::Fut;
use leitung::{Attachment, DeviceInfo, FileKind, Hub, LinkInfo, Pairing, PeerInfo, Result, State, Submitted, TermSink};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc, time::Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

pub struct Body {
    /// 200, 206 oder 416
    pub status: u16,
    pub mime: String,
    pub length: u64,
    /// Kopf content-range, wenn nur ein Teil kommt
    pub range: Option<String>,
    pub from: Origin,
}
pub enum Origin {
    Far(leitung::FarFile),
    Demo(crate::demo::Slices),
    /// Liegt schon bereit
    #[cfg(test)]
    Here(Vec<u8>),
}
impl Body {
    /// Das nächste Stück, None am Ende. Reißt die Leitung davor, kommt ein Fehler
    pub async fn chunk(&mut self) -> Result<Option<Vec<u8>>> {
        Ok(match &mut self.from {
            Origin::Far(f) => f.chunk().await?.map(Into::into),
            Origin::Demo(s) => s.next(),
            #[cfg(test)]
            Origin::Here(all) if all.is_empty() => None,
            #[cfg(test)]
            Origin::Here(all) => Some(all.drain(..all.len().min(64 * 1024)).collect()),
        })
    }
}
pub trait Pipe: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Pipe for T {}
/// Bekommt, wie viel schon draußen ist
pub type Sent = Box<dyn FnMut(u64) + Send>;
/// Fallen lassen hängt ab
pub enum Hold {
    Far(Attachment),
    #[allow(dead_code)]
    Demo(crate::demo::Watch),
}

/// Gleiche Bedeutung wie die Methoden von [`Hub`]
pub trait Engine: Send + Sync {
    fn start(&self);
    fn pause(&self);
    fn resume(&self);
    fn network_changed(&self);
    /// Jede Kopplung weiß seit dem letzten Aufwachen, woran sie ist: Leitung samt Stand, oder ihr PC ist nicht da
    fn settled(&self) -> bool;
    fn close(&self);
    fn state(&self) -> Arc<State>;
    fn peers(&self) -> Vec<PeerInfo>;
    fn pairing(&self) -> Option<Pairing>;
    fn device(&self) -> DeviceInfo;
    fn check_link(&self, link: &str) -> Result<LinkInfo>;
    fn join(&self, link: String) -> Fut<Result<()>>;
    fn confirm(&self, same: bool);
    fn cancel_pairing(&self);
    fn update_peer(&self, id: &str, name: Option<&str>, color: Option<&str>);
    fn remove_peer(&self, id: &str);
    fn set_device_name(&self, name: &str) -> Result<()>;
    fn set_proxy_code(&self, proxy: &str, code: &str) -> Result<()>;
    fn call(&self, method: &'static str, args: Value) -> Fut<Result<Value>>;
    /// Geschickt ist es mit dem Aufruf; warten muss nur, wer wissen will, ob es drüben ankam. Was nicht ankommt, meldet die Leitung mit `Events::unsent`
    fn write(&self, pty: &str, data: &str) -> Fut<bool>;
    /// Fügt bei Claude ein und schickt ab, außer dort ist gerade eine Frage offen. Was daraus wurde, sagt allein das Ergebnis
    fn submit(&self, pty: &str, text: &str) -> Fut<Result<Submitted>>;
    /// Antwort auf eine offene Frage: höchstens einmal, nur auf der Leitung, die gerade steht. Eingereiht ist sie mit dem ersten Schritt. Ok = wann der PC sie quittiert hat; was daran scheitert, sagt allein das Ergebnis
    /// seen = `asked` in dem Augenblick, in dem der Mensch die Taste drückte
    fn answer(&self, pty: &str, data: &str, seen: &str) -> Fut<Result<Instant>>;
    /// Marke der Frage, die dort gerade zu sehen ist: Damit lehnt der PC eine Antwort ab, die inzwischen einer anderen gälte
    fn asked(&self, _pty: &str) -> String {
        String::new()
    }
    /// Einmal zum PC und zurück, hinter allem her, was er schon geschickt hat
    fn echo(&self, pty: &str) -> Fut<Result<()>>;
    fn resize(&self, pty: &str, cols: u16, rows: u16);
    fn viewing(&self, ptys: &[String], session: &str);
    fn attach(&self, pty: &str, sink: Arc<dyn TermSink>, resume: bool) -> Hold;
    fn file(&self, kind: FileKind, id: String, rel: Option<String>, range: Option<String>) -> Fut<Result<Body>>;
    fn upload(&self, project: String, name: String, file: PathBuf, size: u64, sent: Sent) -> Fut<Result<String>>;
    fn tcp(&self, project: String, port: u16) -> Fut<Result<Box<dyn Pipe>>>;
}

impl Engine for Hub {
    fn start(&self) {
        Hub::start(self)
    }
    fn pause(&self) {
        Hub::pause(self)
    }
    fn resume(&self) {
        Hub::resume(self)
    }
    fn network_changed(&self) {
        Hub::network_changed(self)
    }
    fn settled(&self) -> bool {
        Hub::settled(self)
    }
    fn close(&self) {
        Hub::close(self)
    }
    fn state(&self) -> Arc<State> {
        Hub::state(self)
    }
    fn peers(&self) -> Vec<PeerInfo> {
        Hub::peers(self)
    }
    fn pairing(&self) -> Option<Pairing> {
        Hub::pairing(self)
    }
    fn device(&self) -> DeviceInfo {
        Hub::device(self)
    }
    fn check_link(&self, link: &str) -> Result<LinkInfo> {
        Hub::check_link(self, link)
    }
    fn join(&self, link: String) -> Fut<Result<()>> {
        let hub = self.clone();
        Box::pin(async move { Hub::join(&hub, &link).await })
    }
    fn confirm(&self, same: bool) {
        Hub::confirm(self, same)
    }
    fn cancel_pairing(&self) {
        Hub::cancel_pairing(self)
    }
    fn update_peer(&self, id: &str, name: Option<&str>, color: Option<&str>) {
        Hub::update_peer(self, id, name, color)
    }
    fn remove_peer(&self, id: &str) {
        Hub::remove_peer(self, id)
    }
    fn set_device_name(&self, name: &str) -> Result<()> {
        Hub::set_device_name(self, name)
    }
    fn set_proxy_code(&self, proxy: &str, code: &str) -> Result<()> {
        Hub::set_proxy_code(self, proxy, code)
    }
    fn call(&self, method: &'static str, args: Value) -> Fut<Result<Value>> {
        let hub = self.clone();
        Box::pin(async move { Hub::call(&hub, method, args).await })
    }
    fn write(&self, pty: &str, data: &str) -> Fut<bool> {
        let said = Hub::write(self, pty, data);
        Box::pin(async move { said.await.is_ok() })
    }
    fn submit(&self, pty: &str, text: &str) -> Fut<Result<Submitted>> {
        let (hub, pty, text) = (self.clone(), pty.to_owned(), text.to_owned());
        Box::pin(async move { Hub::submit(&hub, &pty, &text).await })
    }
    fn answer(&self, pty: &str, data: &str, seen: &str) -> Fut<Result<Instant>> {
        let (hub, pty, data, seen) = (self.clone(), pty.to_owned(), data.to_owned(), seen.to_owned());
        Box::pin(async move { Ok(Hub::answer(&hub, &pty, &data, &seen).await?.into()) })
    }
    fn asked(&self, pty: &str) -> String {
        Hub::asked(self, pty)
    }
    fn echo(&self, pty: &str) -> Fut<Result<()>> {
        let (hub, pty) = (self.clone(), pty.to_owned());
        Box::pin(async move { Hub::echo(&hub, &pty).await })
    }
    fn resize(&self, pty: &str, cols: u16, rows: u16) {
        Hub::resize(self, pty, cols, rows)
    }
    fn viewing(&self, ptys: &[String], session: &str) {
        Hub::viewing(self, ptys, session)
    }
    fn attach(&self, pty: &str, sink: Arc<dyn TermSink>, resume: bool) -> Hold {
        Hold::Far(Hub::attach(self, pty, sink, resume))
    }
    fn file(&self, kind: FileKind, id: String, rel: Option<String>, range: Option<String>) -> Fut<Result<Body>> {
        let hub = self.clone();
        Box::pin(async move {
            let f = Hub::file(&hub, kind, &id, rel.as_deref(), range.as_deref()).await?;
            Ok(Body { status: f.status, mime: f.content_type.clone(), length: f.length, range: f.content_range.clone(), from: Origin::Far(f) })
        })
    }
    fn upload(&self, project: String, name: String, file: PathBuf, size: u64, sent: Sent) -> Fut<Result<String>> {
        let hub = self.clone();
        Box::pin(async move {
            // Genau so viel wie eben gemessen: Die Datei kann währenddessen noch wachsen
            let body = tokio::fs::File::open(file).await.map_err(|_| leitung::Msg::new("app.errFileGone"))?.take(size);
            Hub::upload(&hub, &project, &name, size, body, sent).await
        })
    }
    fn tcp(&self, project: String, port: u16) -> Fut<Result<Box<dyn Pipe>>> {
        let hub = self.clone();
        Box::pin(async move { Ok(Box::new(Hub::tcp(&hub, &project, port).await?) as Box<dyn Pipe>) })
    }
}
