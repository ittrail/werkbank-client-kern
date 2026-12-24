//! Der Weg zum Proxy: Verbindung, äußeres TLS, WebSocket, und eine Leitung als gewöhnlicher Bytestrom. Gegenstück zum unteren Teil von `relay-client.ts`.
use std::{future::Future, io, net::SocketAddr, pin::Pin, sync::{Arc, OnceLock}, task::{Context, Poll, ready}, time::Duration};

use bytes::{Buf, Bytes};
use futures_util::{Sink, Stream, StreamExt, stream::FuturesUnordered};
use rustls::pki_types::ServerName;
use tokio::{io::{AsyncRead, AsyncWrite, ReadBuf}, net::TcpStream, time::{Instant, Sleep, sleep, timeout}};
use tokio_tungstenite::{WebSocketStream, client_async_with_config, tungstenite::{self, Message, protocol::{CloseFrame, WebSocketConfig}}};

use crate::proto::{CHUNK, DEAD, Proxy};

/// Warum der Proxy nicht zu erreichen war
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectError { Unreachable, Certificate, Http(u16) }

pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub(crate) type Socket = WebSocketStream<Box<dyn Io>>;

/// Äußeres TLS, erst gebaut, wenn es gebraucht wird
pub(crate) struct Net { tls: OnceLock<Arc<rustls::ClientConfig>> }
impl Net {
    pub fn new(tls: Option<Arc<rustls::ClientConfig>>) -> Self {
        let cell = OnceLock::new();
        if let Some(t) = tls { let _ = cell.set(t); }
        Self { tls: cell }
    }
    fn config(&self) -> Result<Arc<rustls::ClientConfig>, ConnectError> {
        use rustls_platform_verifier::BuilderVerifierExt;
        if let Some(c) = self.tls.get() { return Ok(c.clone()); }
        let made = rustls::ClientConfig::builder_with_provider(crate::tls::provider())
            .with_safe_default_protocol_versions().and_then(|b| b.with_platform_verifier()).map_err(|_| ConnectError::Certificate)?;
        let mut c = made.with_no_client_auth();
        c.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(self.tls.get_or_init(|| Arc::new(c)).clone())
    }

    /// Öffnet einen WebSocket. max = größte Nachricht, die wir annehmen.
    pub async fn open(&self, proxy: &Proxy, path: &str, max: usize) -> Result<(Socket, Route), ConnectError> {
        timeout(Duration::from_secs(15), self.open_now(proxy, path, max)).await.unwrap_or(Err(ConnectError::Unreachable))
    }
    async fn open_now(&self, proxy: &Proxy, path: &str, max: usize) -> Result<(Socket, Route), ConnectError> {
        #[cfg(test)]
        if let Some(track) = crate::zug::track(proxy.port) { return track.open(proxy, path, max).await; }
        let tcp = connect(&proxy.name, proxy.port).await.map_err(|_| ConnectError::Unreachable)?;
        let route = Route { local: tcp.local_addr().ok(), far: tcp.peer_addr().ok() };
        let _ = tcp.set_nodelay(true); // ein Tastendruck wartet nicht auf den nächsten
        let io: Box<dyn Io> = if proxy.plain { Box::new(tcp) } else {
            let name = ServerName::try_from(proxy.name.trim_matches(['[', ']']).to_owned()).map_err(|_| ConnectError::Unreachable)?;
            Box::new(tokio_rustls::TlsConnector::from(self.config()?).connect(name, tcp).await.map_err(|e| {
                // Nur ein abgelehntes Zertifikat ist eines; alles andere heißt, dass dort kein TLS läuft oder die Verbindung abriss
                let cert = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()).is_some_and(|e| matches!(e, rustls::Error::InvalidCertificate(_)));
                if cert { ConnectError::Certificate } else { ConnectError::Unreachable }
            })?)
        };
        Self::greet(proxy, path, max, io, route).await
    }
    pub async fn greet(proxy: &Proxy, path: &str, max: usize, io: Box<dyn Io>, route: Route) -> Result<(Socket, Route), ConnectError> {
        // Geschrieben wird sofort. Mehr als ein Stück liegt nie hier: Vor dem nächsten muss das vorige draußen sein
        let config = WebSocketConfig::default().read_buffer_size(16 * 1024).write_buffer_size(0).max_write_buffer_size(4 * CHUNK).max_message_size(Some(max)).max_frame_size(Some(max));
        match client_async_with_config(proxy.socket(path), io, Some(config)).await {
            Ok((ws, _)) => Ok((ws, route)),
            Err(tungstenite::Error::Http(r)) => Err(ConnectError::Http(r.status().as_u16())),
            Err(tungstenite::Error::Io(_)) => Err(ConnectError::Unreachable),
            Err(_) => Err(ConnectError::Http(0)),
        }
    }
}

/// Alle Adressen des Namens leicht versetzt, abwechselnd IPv6 und IPv4: In einem Netz, in dem eine der beiden ins Leere geht, wartet sonst jeder Versuch bis zum Zeitlimit.
async fn connect(name: &str, port: u16) -> io::Result<TcpStream> {
    let all: Vec<SocketAddr> = tokio::net::lookup_host((name.trim_matches(['[', ']']), port)).await?.collect();
    let (six, four): (Vec<_>, Vec<_>) = all.into_iter().partition(SocketAddr::is_ipv6);
    let mut next = Vec::new();
    for i in 0..six.len().max(four.len()) { next.extend(six.get(i)); next.extend(four.get(i)); }
    let mut next = next.into_iter().copied().take(8);
    let (mut tries, mut last) = (FuturesUnordered::new(), io::Error::from(io::ErrorKind::AddrNotAvailable));
    loop {
        let more = next.next();
        let waiting = more.is_none();
        if let Some(a) = more { tries.push(TcpStream::connect(a)); }
        if tries.is_empty() { return Err(last); }
        tokio::select! {
            r = tries.next() => match r { Some(Ok(s)) => return Ok(s), Some(Err(e)) => last = e, None => {} },
            () = sleep(Duration::from_millis(250)), if !waiting => {}
        }
    }
}

/// Über welche eigene Adresse eine Verbindung läuft
#[derive(Debug, Clone, Copy)]
pub(crate) struct Route { pub local: Option<SocketAddr>, pub far: Option<SocketAddr> }
impl Route {
    /// Nähme eine neue Verbindung heute denselben Weg? Ein UDP-Socket verrät es, ohne etwas zu senden.
    pub fn same(&self) -> bool {
        let (Some(local), Some(far)) = (self.local, self.far) else { return false };
        let any: SocketAddr = if far.is_ipv6() { (std::net::Ipv6Addr::UNSPECIFIED, 0).into() } else { (std::net::Ipv4Addr::UNSPECIFIED, 0).into() };
        let now = std::net::UdpSocket::bind(any).and_then(|s| { s.connect(far)?; s.local_addr() });
        now.is_ok_and(|a| a.ip() == local.ip())
    }
}

/// Eine Leitung durch den Proxy als Bytestrom. Ab hier gilt alles als mitgelesen, bis TLS steht.
pub(crate) struct Line {
    ws: Socket,
    pub route: Route,
    rest: Bytes,
    ended: bool,
    /// Kommt so lange gar nichts, auch kein Ping vom Proxy, ist die Leitung tot
    silence: Pin<Box<Sleep>>,
    /// Zuletzt wurde etwas abgenommen: Bis zum nächsten Lesen sagt die Stille nichts
    fresh: bool,
}
impl Line {
    pub fn new(ws: Socket, route: Route) -> Self { Self { ws, route, rest: Bytes::new(), ended: false, silence: Box::pin(sleep(DEAD)), fresh: true } }
    fn heard(&mut self) { self.silence.as_mut().reset(Instant::now() + DEAD); }
}
fn torn() -> io::Error { io::Error::new(io::ErrorKind::ConnectionReset, "Leitung abgerissen") }
fn failed(e: tungstenite::Error) -> io::Error { match e { tungstenite::Error::Io(e) => e, _ => torn() } }

impl AsyncRead for Line {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let me = &mut *self;
        if std::mem::take(&mut me.fresh) { me.heard(); }
        loop {
            if !me.rest.is_empty() {
                let n = me.rest.len().min(buf.remaining());
                buf.put_slice(&me.rest[..n]);
                me.rest.advance(n);
                me.fresh = true;
                return Poll::Ready(Ok(()));
            }
            if me.ended { return Poll::Ready(Ok(())); }
            match Pin::new(&mut me.ws).poll_next(cx) {
                Poll::Ready(Some(Ok(m))) => {
                    me.heard();
                    match m {
                        Message::Binary(b) => me.rest = b,
                        Message::Ping(_) | Message::Pong(_) => {}
                        Message::Close(f) if f.as_ref().is_some_and(|f| u16::from(f.code) == 1000) => me.ended = true,
                        _ => return Poll::Ready(Err(torn())), // Text hat hier nichts verloren, ein anderer Grund zum Schließen ist ein Abriss
                    }
                }
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(failed(e))),
                Poll::Ready(None) => return Poll::Ready(Err(torn())),
                Poll::Pending => return me.silence.as_mut().poll(cx).map(|()| Err(io::Error::new(io::ErrorKind::TimedOut, "Leitung verstummt"))),
            }
        }
    }
}
impl AsyncWrite for Line {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        ready!(Pin::new(&mut self.ws).poll_ready(cx)).map_err(failed)?;
        let n = data.len().min(CHUNK);
        Pin::new(&mut self.ws).start_send(Message::Binary(Bytes::copy_from_slice(&data[..n]))).map_err(failed)?;
        Poll::Ready(Ok(n))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.ws).poll_flush(cx).map_err(failed) }
    /// Schließt ordentlich, sobald alles Geschriebene draußen ist
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(Pin::new(&mut self.ws).poll_ready(cx)).map_err(failed)?;
        match Pin::new(&mut self.ws).start_send(Message::Close(Some(CloseFrame { code: 1000.into(), reason: Default::default() }))) {
            // Schon geschlossen, von hier oder drüben
            Ok(()) | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::Protocol(_)) => {}
            Err(e) => return Poll::Ready(Err(failed(e))),
        }
        Pin::new(&mut self.ws).poll_flush(cx).map_err(failed)
    }
}
