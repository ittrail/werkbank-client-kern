//! TLS 1.3 über eine beliebige Leitung, mit festgenagelter Gegenstelle. Gegenstück zu `tunnel.ts`.
//! Wer am anderen Ende sitzt, sagt allein der Schlüssel in seinem Zertifikat. Namen, Aussteller und Laufzeiten darin zählen nicht.
use std::{io, sync::{Arc, atomic::{AtomicU8, Ordering}}, time::Duration};

use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, ProtocolVersion, SignatureAlgorithm, SignatureScheme,
    client::{ResolvesClientCert, Resumption, danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier}},
    crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime}, sign::{CertifiedKey, Signer as TlsSigner, SigningKey},
};
use tokio::{io::{AsyncRead, AsyncReadExt, AsyncWrite}, time::timeout};
use tokio_rustls::{TlsConnector, client::TlsStream};

use crate::ident::{DeviceId, Identity, Signer, spki_of};

/// Rechnet mit ring. Die zweite Wahl aws-lc bringt zwar auch ML-KEM mit, aber OpenSSL-Code unter einer Lizenz, die hier nicht hinein darf, und einen C-Bau für jedes Ziel.
#[expect(deprecated)]
pub(crate) fn provider() -> Arc<CryptoProvider> { Arc::new(rustls::crypto::ring::default_provider()) }

/// WrongPeer: am anderen Ende sitzt jemand anderes. Refused: Sie will uns nicht (mehr). NoIdentity: kein brauchbares Zertifikat. Key: Der eigene Schlüssel ist nicht zu haben.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TunnelError { WrongPeer, Refused, NoIdentity, Gone, Time, Tls, Key }

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CERT: usize = 4096;

/// Fertig verschlüsselt, die Gegenstelle ist bewiesen und hat zugestimmt
pub(crate) struct Secure<S> { pub stream: TlsStream<S> }

#[derive(Debug)]
struct Key(Arc<Slot>);
struct Slot { signer: Arc<dyn Signer>, failed: AtomicU8 }
impl std::fmt::Debug for Slot { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Schlüssel") } }
impl SigningKey for Key {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn TlsSigner>> {
        offered.contains(&SignatureScheme::ECDSA_NISTP256_SHA256).then(|| Box::new(Key(self.0.clone())) as Box<dyn TlsSigner>)
    }
    fn algorithm(&self) -> SignatureAlgorithm { SignatureAlgorithm::ECDSA }
}
impl TlsSigner for Key {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        self.0.signer.sign(message).map_err(|_| { self.0.failed.store(1, Ordering::Relaxed); Error::General("Schlüssel nicht verfügbar".into()) })
    }
    fn scheme(&self) -> SignatureScheme { SignatureScheme::ECDSA_NISTP256_SHA256 }
}
#[derive(Debug)]
struct Mine(Arc<CertifiedKey>);
impl ResolvesClientCert for Mine {
    fn resolve(&self, _hints: &[&[u8]], _schemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> { Some(self.0.clone()) }
    fn has_certs(&self) -> bool { true }
}

const FOREIGN: u8 = 1;
const UNUSABLE: u8 = 2;
/// Prüft statt einer Kette allein die Kennung
#[derive(Debug)]
struct Pinned { peer: DeviceId, algorithms: WebPkiSupportedAlgorithms, verdict: Arc<AtomicU8> }
impl ServerCertVerifier for Pinned {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, _chain: &[CertificateDer<'_>], _name: &ServerName<'_>, _ocsp: &[u8], _now: UnixTime) -> Result<ServerCertVerified, Error> {
        let no = |why: u8| { self.verdict.store(why, Ordering::Relaxed); Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)) };
        if cert.len() > MAX_CERT { return no(UNUSABLE); }
        let Some(id) = spki_of(cert).and_then(|s| DeviceId::of_spki(&s)) else { return no(UNUSABLE) };
        if id.same(&self.peer) { Ok(ServerCertVerified::assertion()) } else { no(FOREIGN) }
    }
    fn verify_tls12_signature(&self, _m: &[u8], _c: &CertificateDer<'_>, _d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { Err(Error::General("nur TLS 1.3".into())) }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> { verify_tls13_signature(m, c, d, &self.algorithms) }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { vec![SignatureScheme::ECDSA_NISTP256_SHA256] }
}

/// Wählt an. Fertig erst, wenn die Gegenstelle bewiesen ist **und** zugestimmt hat: Bei TLS 1.3 ist der Client fertig, bevor der Server sein Zertifikat gesehen hat,
/// deshalb sagt der Server als Erstes mit einem Byte, ob er ihn will.
pub(crate) async fn secure<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(line: S, me: &Identity, peer: DeviceId) -> Result<Secure<S>, TunnelError> {
    let (verdict, slot) = (Arc::new(AtomicU8::new(0)), Arc::new(Slot { signer: me.signer.clone(), failed: AtomicU8::new(0) }));
    let provider = provider();
    let algorithms = provider.signature_verification_algorithms;
    // Jede Leitung hat ihren eigenen Kontext: Es gibt nichts, was sich wiederaufnehmen ließe
    let mut config = ClientConfig::builder_with_provider(provider).with_protocol_versions(&[&rustls::version::TLS13]).map_err(|_| TunnelError::Tls)?
        .dangerous().with_custom_certificate_verifier(Arc::new(Pinned { peer, algorithms, verdict: verdict.clone() }))
        .with_client_cert_resolver(Arc::new(Mine(Arc::new(CertifiedKey::new(vec![me.cert.clone().into()], Arc::new(Key(slot.clone())))))));
    config.alpn_protocols = vec![b"h2".to_vec()];
    config.resumption = Resumption::disabled();
    config.enable_sni = false;
    let connect = async move {
        let name = ServerName::try_from("werkbank").map_err(|_| io::Error::other("Name"))?;
        let mut s = TlsConnector::from(Arc::new(config)).connect(name, line).await?;
        let mut yes = [0]; // genau ein Byte: Was danach kommt, gehört schon dem Nächsten
        s.read_exact(&mut yes).await?;
        io::Result::Ok((s, yes[0] == 1))
    };
    // Unterschreiben im Sicherheitsspeicher kann dauern und blockiert. Darum läuft der ganze Handschlag auf einem Thread, der sonst niemanden bedient
    let rt = tokio::runtime::Handle::current();
    let done = tokio::task::spawn_blocking(move || rt.block_on(timeout(TIMEOUT, connect))).await.map_err(|_| TunnelError::Tls)?;
    let (stream, yes) = match done {
        Err(_) => return Err(TunnelError::Time),
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return Err(match verdict.load(Ordering::Relaxed) {
            FOREIGN => TunnelError::WrongPeer,
            UNUSABLE => TunnelError::NoIdentity,
            _ if slot.failed.load(Ordering::Relaxed) != 0 => TunnelError::Key,
            _ if e.get_ref().is_some_and(|e| e.is::<Error>()) => TunnelError::Tls,
            _ => TunnelError::Gone,
        }),
    };
    if !yes { return Err(TunnelError::Refused); }
    let c = stream.get_ref().1;
    if c.protocol_version() != Some(ProtocolVersion::TLSv1_3) || c.alpn_protocol() != Some(b"h2") { return Err(TunnelError::NoIdentity); }
    Ok(Secure { stream })
}
