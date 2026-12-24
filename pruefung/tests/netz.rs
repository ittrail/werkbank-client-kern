//! Der Weg zum Proxy, wie er draußen aussieht: hinter TLS, mit falschem Zertifikat, über ein langsames Netz.
mod gemeinsam;
use std::time::{Duration, Instant};

use gemeinsam::*;
use rustls::pki_types::{CertificateDer, pem::PemObject};
use werkbank_leitung::*;

#[tokio::test(flavor = "multi_thread")]
async fn proxy_hinter_tls() {
    let other = Other::start();
    let tls = other.js("w.r = await w.road('Werkstatt-7319!'); w.a = await w.pc('Büro-PC', w.r, 'Werkstatt-7319!'); w.a.set({ projects: [w.project('laden')] }); return w.withTls(w.r)").await;
    let link = async || {
        let l = other.js("const r = await w.a.hub.invite(w.ALL); return r.link").await;
        format!("{}/koppeln#{}", tls["url"].as_str().unwrap(), l.as_str().unwrap().split_once('#').unwrap().1)
    };
    // Ein Zertifikat, dem das Gerät nicht traut: geprüft vom System selbst, und zum Proxy geht nichts hinaus
    let stranger = Phone::with(None);
    other.js("w.r.down = 0").await;
    assert_eq!(fails(stranger.hub.join(&link().await).await), "remote.relayCertificate");
    // Eines, dem es traut: der ganze Weg über wss
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(tls["cert"].as_str().unwrap().as_bytes()).unwrap()).unwrap();
    let phone = Phone::with(Some(trusting(roots)));
    ok(phone.hub.join(&link().await).await);
    let code = phone.hub.pairing().unwrap().code;
    until("Ziffern drüben", async || other.js("return w.a.hub.state().pairing?.code ?? ''").await == code.as_str()).await;
    phone.hub.confirm(true);
    other.js("w.a.hub.confirm(true)").await;
    until("gekoppelt", async || !phone.hub.peers().is_empty()).await;
    phone.connected().await;
    assert_eq!((phone.hub.state().projects.len(), phone.hub.peers()[0].proxy.as_str()), (1, tls["url"].as_str().unwrap()));
}

/// Ein großer Stand über ein schwaches Netz dauert, reißt aber nicht ab und fängt nicht immer wieder von vorne an
#[tokio::test(flavor = "multi_thread")]
async fn grosser_stand_ueber_langsames_netz() {
    let (other, phone) = (Other::start(), Phone::new());
    other.js("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r); w.a.set({ projects: [w.project('laden')], sessions: Array.from({ length: 5000 }, (_, i) => w.session('s' + i, 'laden', { title: 'Sitzung ' + i, lastPrompt: 'x'.repeat(400) })) }); w.r.rate = 100_000").await;
    let start = Instant::now();
    phone.join(&other, "a", "w.ALL").await;
    phone.hub.confirm(true);
    other.js("w.a.hub.confirm(true)").await;
    let mut most = 0;
    while phone.hub.state().sessions.len() < 5000 {
        most = most.max(other.js("return w.a.hub.state().peers[0]?.status === 'verbunden' ? 1 : 0").await.as_u64().unwrap());
        assert!(start.elapsed() < Duration::from_secs(60), "nach einer Minute noch kein Stand");
        wait(250).await;
    }
    let took = start.elapsed();
    println!("5000 Sitzungen mit 100 KB/s: {took:?}");
    assert!(took > Duration::from_secs(26), "zu schnell, um die Frist von früher zu berühren: {took:?}");
    assert_eq!(phone.status(), PeerStatus::Connected);
    // Währenddessen Getipptes und Aufrufe kommen trotzdem durch
    let start = Instant::now();
    assert!(phone.hub.call("search", serde_json::json!(["x"])).await.is_ok());
    assert!(start.elapsed() < Duration::from_secs(5));
}
