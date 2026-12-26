//! Einmal ganz durch: Proxy, Kopplung, Leitung, TLS, HTTP/2, Stand. Mit und ohne Zugangscode.
mod gemeinsam;
use gemeinsam::*;
use werkbank_leitung::*;

async fn through(code: &str) {
    let other = Other::start();
    other.js(format!("w.r = await w.road('{code}'); w.a = await w.pc('Büro-PC', w.r, '{code}'); w.a.set({{ projects: [w.project('laden', {{ hue: 5 }})], sessions: [w.session('s1', 'laden', {{ title: 'Kasse 🙂' }})] }})")).await;
    let phone = Phone::new();
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    let s = phone.hub.state();
    assert_eq!((s.projects.len(), s.sessions.len()), (1, 1));
    assert_eq!((&*s.sessions[0].title, s.projects[0].hue, bare(&s.sessions[0].id)), ("Kasse 🙂", 5, "s1"));
    let p = &phone.hub.peers()[0];
    assert_eq!((&*p.name, &*p.version, p.granted), ("Büro-PC", "1.1.0", Some(Granted { projects: Shared::All, level: Level::Work, limits: Some(true) })));
    assert_eq!(peer_of(&s.projects[0].id), p.key);
    // Auch nach einem Neustart, dann ohne Link, also mit dem gemerkten Code
    let phone = phone.restart();
    assert_eq!(phone.hub.state().sessions[0].title, "Kasse 🙂", "der letzte Stand steht sofort da");
    phone.connected().await;
}
#[tokio::test(flavor = "multi_thread")]
async fn ohne_zugangscode() { through("").await; }
#[tokio::test(flavor = "multi_thread")]
async fn mit_zugangscode() { through("Werkstatt-7319!").await; }
