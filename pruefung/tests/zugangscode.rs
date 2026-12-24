//! Ein Proxy, der einen Zugangscode verlangt: vom gescannten Link bis zum geänderten Code. Die Codes hier sind erfunden.
mod gemeinsam;
use gemeinsam::*;
use werkbank_leitung::*;

const CODE: &str = "Werkstatt-7319!";
const NEW: &str = "Neues=Schloss_42#";
/// Proxy mit Code und ein PC, der ihn kennt
async fn locked() -> Other {
    let other = Other::start();
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); w.a.set({{ projects: [w.project('laden')], sessions: [w.session('s1', 'laden')] }})")).await;
    other
}
async fn link(other: &Other) -> String { other.js("const r = await w.a.hub.invite(w.ALL); return r.link").await.as_str().unwrap().to_owned() }
fn locks(p: &Phone) -> Option<String> { let i = &p.hub.peers()[0]; i.proxy_locked.then(|| i.proxy_error.as_ref().map_or_else(String::new, |m| m.key().to_owned())) }

/// So kommt es beim Menschen an: Link scannen, Ziffern vergleichen, arbeiten, App neu starten, weiterarbeiten
#[tokio::test(flavor = "multi_thread")]
async fn gescannter_link_bis_nach_dem_neustart() {
    let (other, phone) = (locked().await, Phone::new());
    let l = link(&other).await;
    assert!(l.contains("/koppeln#") && l.contains('~'), "Form des Links");
    assert!(ok(phone.hub.check_link(&l)).has_code);
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    assert_eq!((phone.hub.state().sessions.len(), locks(&phone)), (1, None));
    // Der Code steht nur verschlüsselt auf dem Gerät und in keiner Meldung. Bekommt eine Datei zwischen Auflisten und Lesen ihren endgültigen Namen, geht es von vorn los
    let files = (0..100).find_map(|_| std::fs::read_dir(&phone.dir).unwrap().map(|f| std::fs::read(f?.path())).collect::<std::io::Result<Vec<_>>>().ok()).expect("alle Dateien gelesen");
    assert!(!files.is_empty() && !files.iter().any(|f| f.windows(CODE.len()).any(|w| w == CODE.as_bytes())));
    let phone = phone.restart();
    phone.connected().await;
    assert_eq!(ok(phone.hub.call("search", serde_json::json!(["wort"])).await)[0]["text"], "wort auf Büro-PC");
    // und noch einmal, wenn auch der Proxy neu startet
    let phone = phone.restart();
    other.js("await w.r.restart()").await;
    phone.connected().await;
}

/// Der Betreiber ändert den Code: Die App sagt, was los ist, fragt danach und arbeitet weiter, ohne neu zu koppeln
#[tokio::test(flavor = "multi_thread")]
async fn code_wird_geaendert() {
    let (other, phone) = (locked().await, Phone::new());
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    let proxy = phone.hub.peers()[0].proxy.clone();
    other.js(format!("await w.r.restart('{NEW}'); await w.a.hub.setup({{ code: '{NEW}' }})")).await;
    until("falscher Code gemeldet", async || locks(&phone).as_deref() == Some("remote.relayCodeWrong")).await;
    until("nicht mehr verbunden", async || phone.status() != PeerStatus::Connected).await;
    assert_eq!(phone.hub.state().sessions.len(), 1, "der letzte Stand bleibt zu sehen");
    // Mit demselben falschen Code klopft die App nicht dauernd an
    other.js("await w.a.hub.enable(false); w.r.count = 0").await;
    wait(3000).await;
    assert!(other.js("const n = w.r.count; await w.a.hub.enable(true); return n").await.as_u64().unwrap() <= 1);
    assert_eq!(fails(phone.hub.set_proxy_code(&proxy, "kurz")), "remote.errProxyCode");
    ok(phone.hub.set_proxy_code(&proxy, "ganz-falsch-geraten"));
    until("auch der ist falsch", async || locks(&phone).as_deref() == Some("remote.relayCodeWrong")).await;
    ok(phone.hub.set_proxy_code(&proxy, ""));
    until("ohne Code fehlt er", async || locks(&phone).as_deref() == Some("remote.relayCodeNeeded")).await;
    ok(phone.hub.set_proxy_code(&proxy, NEW));
    phone.works().await;
    assert_eq!(locks(&phone), None);
    let phone = phone.restart();
    phone.connected().await;
}

/// Ein neuer Link bringt den neuen Code mit; bleiben darf er erst, wenn die Kopplung steht
#[tokio::test(flavor = "multi_thread")]
async fn neuer_code_kommt_mit_einem_link() {
    let (other, phone) = (locked().await, Phone::new());
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    other.js(format!("await w.r.restart('{NEW}'); await w.a.hub.setup({{ code: '{NEW}' }}); w.b = await w.pc('Laptop', w.r, '{NEW}')")).await;
    until("ausgesperrt", async || locks(&phone).is_some()).await;
    let l = other.js("const r = await w.b.hub.invite(w.ALL); return r.link").await;
    ok(phone.hub.join(l.as_str().unwrap()).await);
    phone.hub.cancel_pairing();
    until("abgebrochen: der Code gilt nicht", async || locks(&phone).as_deref() == Some("remote.relayCodeWrong")).await;
    phone.pair(&other, "b", "w.ALL").await;
    until("beide verbunden", async || phone.hub.peers().iter().filter(|p| p.status == PeerStatus::Connected).count() == 2).await;
    let phone = phone.restart();
    until("beide wieder verbunden", async || phone.hub.peers().iter().filter(|p| p.status == PeerStatus::Connected).count() == 2).await;
}

/// Ohne oder mit falschem Code im Link geht nichts, und die Meldung sagt, woran es liegt
#[tokio::test(flavor = "multi_thread")]
async fn link_ohne_oder_mit_falschem_code() {
    let (other, phone) = (locked().await, Phone::new());
    let l = link(&other).await;
    let bare = l.split('~').next().unwrap();
    assert_eq!(fails(phone.hub.join(bare).await), "remote.relayCodeNeeded");
    assert_eq!((phone.hub.peers().len(), phone.hub.pairing()), (0, None));
    // „falsch“ mit passender Prüfsumme, wie es ein alter Link täte
    let old = other.js("const c = 'Alter-Code-2025', b = w.Buffer.concat([w.Buffer.from([c.length]), w.Buffer.from(w.sha(w.Buffer.from(c)), 'hex').subarray(0, 4), w.Buffer.from(c)]); return '~' + b.toString('base64url')").await;
    assert_eq!(fails(phone.hub.join(&format!("{bare}{}", old.as_str().unwrap())).await), "remote.relayCodeWrong");
    // Verstümmelter Code: Das merkt schon das Lesen
    assert_eq!(fails(phone.hub.join(&format!("{}_{}", &l[..l.len() - 4], &l[l.len() - 3..])).await), "remote.errLinkBroken");
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
}

/// Der Mensch tippt den Code ein, bevor es irgendeine Kopplung gibt; genannt wird der Proxy so, wie ihn check_link anzeigt
#[tokio::test(flavor = "multi_thread")]
async fn code_vor_der_ersten_kopplung() {
    let (other, phone) = (locked().await, Phone::new());
    let l = link(&other).await;
    let bare = l.split('~').next().unwrap();
    let info = ok(phone.hub.check_link(bare));
    assert!(!info.has_code && !info.proxy.contains('/'));
    let e = phone.hub.join(bare).await.unwrap_err();
    assert_eq!((e.msg.key(), format!("{:?}", e.msg).contains(&info.proxy)), ("remote.relayCodeNeeded", true));
    ok(phone.hub.set_proxy_code(&info.proxy, "ganz-falsch-geraten"));
    assert_eq!(fails(phone.hub.join(bare).await), "remote.relayCodeWrong");
    // Der eigene ist falsch, der im Link richtig: Dann zählt der aus dem Link. Umgekehrt genauso
    ok(phone.hub.join(&l).await);
    phone.hub.cancel_pairing();
    ok(phone.hub.set_proxy_code(&info.proxy, CODE));
    let l = link(&other).await;
    ok(phone.hub.join(l.split('~').next().unwrap()).await);
    phone.hub.cancel_pairing();
    phone.pair(&other, "a", "w.ALL").await;
    let phone = phone.restart();
    phone.connected().await;
}

/// Ein offener Proxy bekommt nachträglich einen Code
#[tokio::test(flavor = "multi_thread")]
async fn offener_proxy_wird_verschlossen() {
    let (other, phone) = (Other::start(), Phone::new());
    other.js("w.r = await w.road(); w.a = await w.pc('Büro-PC', w.r)").await;
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    other.js(format!("await w.r.restart('{CODE}'); await w.a.hub.setup({{ code: '{CODE}' }})")).await;
    until("Code fehlt", async || locks(&phone).as_deref() == Some("remote.relayCodeNeeded")).await;
    let proxy = phone.hub.peers()[0].proxy.clone();
    ok(phone.hub.set_proxy_code(&proxy, CODE));
    phone.works().await;
}

/* ---------------------------------------------------------------- Der Proxy, dessen Code jede App mitbringt */

/// Ein Proxy für alle: ein PC, der ihn kennt, und ein Handy, das nur den mitgelieferten Code hat
async fn open_to_all(accepts: &str, pc: &str) -> (Other, Phone, String) {
    let other = Other::start();
    let url = other.js(format!("w.r = await w.road('{accepts}'); w.a = await w.pc('Büro-PC', w.r, '{pc}'); return w.r.url")).await.as_str().unwrap().to_owned();
    let phone = Phone::knowing(&url, OPEN);
    (other, phone, url)
}
const OPEN: &str = "Offen-fuer-alle-1";
fn bare(l: &str) -> &str { l.split('~').next().unwrap() }

/// Niemand trägt etwas ein, und nichts bleibt gespeichert. Wechselt der Code, sagt die App, dass sie zu alt ist, und nach der Aktualisierung geht es weiter
#[tokio::test(flavor = "multi_thread")]
async fn am_standardproxy_ohne_eigenen_code() {
    let (other, phone, url) = open_to_all(OPEN, OPEN).await;
    let l = link(&other).await;
    assert!(!ok(phone.hub.check_link(&l)).has_code, "der öffentliche ist kein mitgebrachter");
    ok(phone.hub.join(bare(&l)).await);
    phone.hub.cancel_pairing();
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    let phone = phone.restart();
    phone.connected().await;
    assert_eq!(locks(&phone), None);
    // Der Betreiber wechselt ihn: Diese Fassung ist ausgesperrt, und das ist etwas anderes als ein falsch eingetippter
    other.js(format!("await w.r.restart('{NEW}'); await w.a.hub.setup({{ code: '{NEW}' }})")).await;
    until("Fassung zu alt", async || locks(&phone).as_deref() == Some("remote.relayCodeExpired")).await;
    // Ein eigener hilft, und ohne ihn ist es wieder wie vorher
    ok(phone.hub.set_proxy_code(&url, NEW));
    phone.works().await;
    ok(phone.hub.set_proxy_code(&url, ""));
    until("wieder zu alt", async || locks(&phone).as_deref() == Some("remote.relayCodeExpired")).await;
    // Die neue Fassung bringt den neuen mit. Wäre der alte gespeichert, käme sie damit nicht hinein
    let phone = phone.update(Standard { proxy: url, code: NEW.into() });
    phone.works().await;
}

/// Ein eigener geht vor, auch wenn er falsch ist: Kein Ausweichen, kein Link verdrängt ihn, und die Meldung nennt den eigenen
#[tokio::test(flavor = "multi_thread")]
async fn am_standardproxy_geht_der_eigene_vor() {
    let (other, phone, url) = open_to_all(&format!("{OPEN},{CODE}"), CODE).await;
    ok(phone.hub.set_proxy_code(&url, "ganz-falsch-geraten"));
    let l = link(&other).await;
    assert!(l.contains('~'), "so sehen Links einer älteren Werkbank aus");
    for l in [&l, bare(&l)] { assert_eq!(fails(phone.hub.join(l).await), "remote.relayCodeWrong"); }
    ok(phone.hub.set_proxy_code(&url, CODE));
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    // Gibt es den öffentlichen nicht mehr, betrifft das niemanden mit eigenem
    other.js(format!("await w.r.restart('{CODE}')")).await;
    phone.works().await;
    let phone = phone.restart();
    phone.connected().await;
}

/// Der Link einer älteren Werkbank bringt einen anderen Code mit: Er gilt für die Kopplung und bleibt, wenn sie steht. Geht es mit dem öffentlichen schon, bleibt er unbenutzt
#[tokio::test(flavor = "multi_thread")]
async fn am_standardproxy_mit_anderem_code_im_link() {
    let (other, phone, _) = open_to_all(CODE, CODE).await;
    let l = link(&other).await;
    assert!(ok(phone.hub.check_link(&l)).has_code);
    assert_eq!(fails(phone.hub.join(bare(&l)).await), "remote.relayCodeExpired");
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    let phone = phone.restart();
    phone.connected().await;

    let (other, phone, url) = open_to_all(&format!("{OPEN},{CODE}"), OPEN).await;
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    other.js(format!("w.b = await w.pc('Laptop', w.r, '{CODE}')")).await;
    phone.pair(&other, "b", "w.ALL").await;
    until("beide verbunden", async || phone.hub.peers().iter().filter(|p| p.status == PeerStatus::Connected).count() == 2).await;
    let phone = phone.update(Standard { proxy: url, code: "Neue-Fassung-77".into() });
    until("der aus dem Link liegt nirgends", async || locks(&phone).as_deref() == Some("remote.relayCodeExpired")).await;
}

/// Der Link einer Werkbank, die den öffentlichen Code selbst mitbringt: Er trägt immer genau den, nie den eigenen des PCs. Das Handy benutzt ihn und merkt ihn sich nicht
#[tokio::test(flavor = "multi_thread")]
async fn am_standardproxy_mit_dem_link_der_werkbank() {
    let (other, phone) = (Other::start(), Phone::new());
    let opens = other.js("return w.opens").await == true;
    // Eine ältere kennt nur eigene Codes, und den schreibt sie in den Link
    let url = other.js(format!("w.r = await w.road('{OPEN},{CODE}'); w.a = await w.pc('Büro-PC', w.r, w.opens ? '' : '{OPEN}', '{OPEN}'); w.b = await w.pc('Laptop', w.r, '{CODE}', '{OPEN}'); return w.r.url")).await.as_str().unwrap().to_owned();
    let phone = phone.update(Standard { proxy: url.clone(), code: OPEN.into() });
    for (pc, public) in [("a", true), ("b", opens)] {
        let l = other.js(format!("const r = await w.{pc}.hub.invite(w.ALL); return r.link")).await.as_str().unwrap().to_owned();
        assert_eq!(ok(phone.hub.check_link(&l)).has_code, !public);
        let code = other.js(format!("return w.Buffer.from('{}', 'base64url').subarray(5).toString()", l.split('~').nth(1).unwrap())).await;
        assert_eq!(code, if public { OPEN } else { CODE });
        phone.pair(&other, pc, "w.ALL").await;
    }
    until("beide verbunden", async || phone.hub.peers().iter().filter(|p| p.status == PeerStatus::Connected).count() == 2).await;
    let phone = phone.update(Standard { proxy: url, code: "Neue-Fassung-77".into() });
    until("nichts gemerkt", async || locks(&phone).as_deref() == Some("remote.relayCodeExpired")).await;
    println!("Werkbank bringt den öffentlichen Zugangscode mit: {opens}");
}

/// Ein anderer Proxy bekommt den öffentlichen Code nicht von selbst, auch wenn er denselben verlangt
#[tokio::test(flavor = "multi_thread")]
async fn an_einem_fremden_proxy_gilt_er_nicht() {
    let (other, phone) = (Other::start(), Phone::knowing("https://proxy.invalid", OPEN));
    other.js(format!("w.r = await w.road('{OPEN}'); w.a = await w.pc('Büro-PC', w.r, '{OPEN}')")).await;
    assert_eq!(fails(phone.hub.join(bare(&link(&other).await)).await), "remote.relayCodeNeeded");
}
