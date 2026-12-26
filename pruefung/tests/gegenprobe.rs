//! Der Kern gegen echte Werkbanken über den echten Proxy, der einen Zugangscode verlangt: So läuft es beim Menschen.
mod gemeinsam;
use std::{sync::{Arc, atomic::Ordering::Relaxed}, time::Duration};

use gemeinsam::*;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use werkbank_leitung::*;

const CODE: &str = "Werkstatt-7319!";
/// Ein PC mit Projekt, Sitzungen und Terminal, dazu das gekoppelte Handy
async fn pair(share: &str) -> (Other, Phone) {
    let (other, phone) = (Other::start(), Phone::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); w.a.term('t', 'laden'); w.a.set({{ projects: [w.project('laden')], sessions: [w.session('s1', 'laden'), w.session('s2', 'laden')] }})")).await;
    phone.pair(&other, "a", share).await;
    phone.connected().await;
    until("Stand", async || phone.hub.state().sessions.len() == 2).await;
    (other, phone)
}
impl Phone {
    fn tag(&self, x: &str) -> String { with_peer(&self.hub.peers()[0].key, x) }
    fn project(&self) -> String { self.tag("c:\\projects\\laden") }
}
const ID: &str = "w.a.hub.state().peers[0].id";

/* ---------------------------------------------------------------- Stand, Aufrufe, Rechte */

#[tokio::test(flavor = "multi_thread")]
async fn stand_folgt_ueber_abrisse() {
    let (other, phone) = pair("w.ALL").await;
    let first = phone.hub.state();
    for i in 0..60u32 {
        other.js(format!("w.a.set({{ sessions: [w.session('n{i}', 'laden', {{ title: 'Neu {i}', lastActivity: {} }}), ...w.a.st.sessions.filter((_, j) => j % 7 !== 3)], indexing: {} }})", 2000 + i, f64::from(i) / 60.0)).await;
        if i % 9 == 4 { other.js("w.r.cut()").await; }
        wait(u64::from(i % 5) * 12).await;
    }
    let want = other.js("return w.a.st.sessions.map((s) => s.title)").await;
    until("gleicher Stand", async || json!(phone.hub.state().sessions.iter().map(|s| &s.title).collect::<Vec<_>>()) == want).await;
    assert!(Arc::ptr_eq(&first.projects, &phone.hub.state().projects), "Projekte blieben gleich, also auch ihre Liste");
    phone.connected().await;
    // Die Werkbank meldet nur ganze Prozent, sonst käme beim Einlesen jede Änderung einzeln
    assert_eq!(json!(phone.hub.peers()[0].indexing), other.js("return Math.floor(w.a.st.indexing * 100) / 100").await);
}

#[tokio::test(flavor = "multi_thread")]
async fn aufrufe() {
    let (other, phone) = pair("w.ALL").await;
    let (h, s1) = (&phone.hub, phone.tag("s1"));
    // Was hier zu sehen ist, reist im Strom der Eingaben, ein Aufruf in seinem eigenen: Wer zuerst drüben ist, steht nicht fest
    until("Ansicht gemeldet", async || other.js("return w.a.calls.map((c) => c.method)").await == json!(["viewing"])).await;
    assert_eq!(ok(h.call("openSession", json!([{ "sessionId": s1, "cols": 80, "rows": 24 }])).await), json!({ "ok": true, "ptyId": phone.tag("neu-s1") }));
    until("Terminal gemeldet", async || phone.seen.terms.lock().unwrap().iter().any(|t| t.id == phone.tag("neu-s1") && t.project_id == phone.project())).await;
    // Absage der Gegenstelle samt Baustein
    let e = h.call("newSession", json!([{ "projectId": phone.project(), "cwd": "C:\\weg", "cols": 80, "rows": 24 }])).await.unwrap_err();
    assert_eq!((e.msg.key(), serde_json::to_value(&*format!("{:?}", e.msg)).unwrap().to_string().contains("C:")), ("main.folderGone", true));
    assert_eq!(ok(h.call("park", json!([[s1, phone.tag("s2")]])).await), 2);
    assert_eq!(ok(h.call("history", json!([s1])).await), json!({ "turns": [{ "role": "du", "text": "Frage 🙂", "at": 5 }], "before": 0 }));
    assert_eq!(ok(h.call("search", json!(["wort"])).await)[0]["sessionId"], s1);
    let first = ok(h.call("folders", json!([{ "peerId": h.peers()[0].id }, ""])).await);
    assert_eq!(first["dirs"], json!(["C:\\", "D:\\"]));
    // Was es nicht gibt, was nicht passt, was gemischt ist
    assert_eq!(fails(h.call("remoteSetup", json!([{}])).await), "remote.errNotHere");
    assert_eq!(fails(h.call("openSession", json!([{ "sessionId": s1, "cols": 0, "rows": 24 }])).await), "remote.errFailed");
    assert_eq!(fails(h.call("moveSession", json!([s1, with_peer("aaaaaaaaaa", "p")])).await), "remote.errMixed");
    // Anheften und Farbe bleiben hier
    ok(h.call("updateProject", json!([phone.project(), { "pinned": true, "hue": 7 }])).await);
    let p = h.state().projects[0].clone();
    assert_eq!((p.pinned, p.hue), (true, 7));
    let calls = other.js("return w.a.calls.map((c) => c.method)").await;
    assert_eq!(calls, json!(["viewing", "openSession", "newSession", "park", "history", "search"]), "sonst kam drüben nichts an");
    // Ein Aufruf im Augenblick des Abrisses scheitert sauber und wird nie wiederholt
    other.js("w.a.slow.set('createProject', 400); w.a.calls.length = 0").await;
    let run = tokio::join!(h.call("createProject", json!([{ "name": "X", "root": phone.tag("C:\\Projects\\x") }])), async { wait(150).await; other.js("w.r.cut()").await; });
    assert_eq!(fails(run.0), "remote.errLost");
    phone.connected().await;
    assert_eq!(other.js("return w.a.calls.filter((c) => c.method === 'createProject').length").await, 1);
    // Text mit halbem Emoji
    other.js("w.a.asset('f1', 'laden', 'notiz.md', w.Buffer.from('x'))").await;
    until("Datei", async || h.state().assets.len() == 1).await;
    assert_eq!(ok(h.call("assetText", json!([phone.tag("f1")])).await), "Text mit halbem Zeichen: \u{fffd} Ende");
}

#[tokio::test(flavor = "multi_thread")]
async fn rechte() {
    let (other, phone) = pair("w.LOOK").await;
    let (h, t) = (&phone.hub, phone.tag("t"));
    assert_eq!(h.peers()[0].granted.as_ref().map(|g| g.level), Some(Level::View));
    assert_eq!(fails(h.write(&t, "x").await), "remote.errRight");
    assert_eq!(fails(h.call("seen", json!([phone.tag("s1")])).await), "remote.errRight");
    assert_eq!(fails(h.upload(&phone.project(), "a.txt", 1, &b"a"[..], |_| {}).await), "remote.errRight");
    assert_eq!(fails(h.tcp(&phone.project(), 3000).await.map(|_| ())), "remote.errRight");
    let s = Arc::new(Screen::default());
    let _a = h.attach(&t, s.clone(), false);
    other.js("w.a.print('t', 'zusehen')").await;
    until("zusehen geht", async || s.text() == "zusehen").await;
    h.resize(&t, 97, 31); // bleibt liegen, solange nur Ansehen gilt
    // Mehr Recht
    other.js(format!("w.a.hub.update({ID}, {{ share: w.ALL }})")).await;
    until("darf arbeiten", async || h.peers()[0].granted.as_ref().is_some_and(|g| g.level == Level::Work)).await;
    until("tippen geht", async || h.write(&t, "x").await.is_ok()).await;
    until("jetzt gilt auch die Größe", async || other.js("return w.a.ptys.get('t').size").await == json!([97, 31])).await;
    // Alles entzogen: Die Projekte verschwinden, das Terminal ist nicht mehr zu haben, aber nicht beendet, Aufrufe scheitern, verbunden bleiben wir
    h.viewing(std::slice::from_ref(&t), "");
    let looks = async || other.js("return w.a.calls.filter((c) => c.method === 'viewing' && c.args[0].includes('t')).length").await.as_u64().unwrap();
    until("Blick drüben", async || looks().await > 0).await;
    let seen = looks().await;
    other.js(format!("w.a.hub.update({ID}, {{ share: {{ projects: 'keine', ids: [], level: 'lesen' }} }})")).await;
    until("nichts mehr zu sehen", async || h.state().projects.is_empty() && h.state().sessions.is_empty()).await;
    until("Terminal weg", async || s.aways.load(Relaxed) == 1).await;
    other.js("w.a.print('t', ' geheim')").await;
    phone.connected().await;
    assert!(h.call("history", json!([phone.tag("s1")])).await.is_err());
    wait(200).await;
    assert_eq!((s.text(), phone.seen.list.lock().unwrap().len()), ("zusehen".into(), 0));
    // Und wieder erlaubt: Es geht von selbst weiter, und drüben zählt auch unser Blick wieder
    other.js(format!("w.a.hub.update({ID}, {{ share: w.ALL }})")).await;
    until("Terminal wieder da", async || s.text() == "zusehen geheim").await;
    until("Blick wieder drüben", async || looks().await > seen).await;
    until("Liste wieder da", async || *phone.seen.list.lock().unwrap() == ["t"]).await;
    ok(h.write(&t, "y").await);
    other.js("w.a.print('t', ' offen')").await;
    until("läuft weiter", async || s.text() == "zusehen geheim offen").await;
    assert_eq!((*s.end.lock().unwrap(), phone.seen.exits.lock().unwrap().len(), s.aways.load(Relaxed)), (None, 0, 1));
}

/* ---------------------------------------------------------------- Tippen und Terminal */

/// Jeder Tastendruck kommt genau einmal und in der Reihenfolge an, auch wenn die Leitung dauernd reißt
#[tokio::test(flavor = "multi_thread")]
async fn tippen_ueber_abrisse() {
    let (other, phone) = pair("w.ALL").await;
    let (t, mut receipts, mut want) = (phone.tag("t"), Vec::new(), String::new());
    for i in 0..500 {
        let x = format!("{i}ä🙂,");
        want += &x;
        receipts.push(phone.hub.write(&t, &x));
        if i % 90 == 50 { other.js("w.r.cut()").await; }
        if i % 7 == 0 { wait(6).await; }
    }
    phone.hub.resize(&t, 101, 33);
    for r in receipts { ok(r.await); }
    // Während die Leitung länger weg ist, dreht jemand das Handy: Die Größe kommt nach, auch wenn die Werkbank noch weiß, wer da tippt
    let _a = phone.hub.attach(&t, Arc::new(Screen::default()), false);
    until("Größe", async || other.js("return w.a.ptys.get('t').size").await == json!([101, 33])).await;
    other.js("w.a.hub.enable(false)").await;
    until("weg", async || phone.status() != PeerStatus::Connected).await;
    phone.hub.resize(&t, 55, 44);
    other.js("w.a.hub.enable(true)").await;
    phone.connected().await;
    until("Größe nachgereicht", async || other.js("return w.a.ptys.get('t').size").await == json!([55, 44])).await;
    assert_eq!(other.js("return w.a.ptys.get('t').typed").await, want.as_str());
    // War die Werkbank dazwischen aus, weiß sie nichts mehr von uns: Nichts doppelt, Verlorenes wird gemeldet
    other.js("w.a.ptys.get('t').typed = ''; w.r.mute = true").await;
    let lost = phone.hub.write(&t, "verloren?");
    wait(100).await;
    other.js("w.r.cut(); w.r.mute = false; w.a.restart()").await;
    let got = lost.await;
    phone.connected().await;
    let typed = other.js("return w.a.ptys.get('t').typed").await;
    assert!(typed == "" || typed == "verloren?", "nie doppelt: {typed}");
    if typed == "" { assert_eq!(fails(got), "remote.errLost"); assert!(phone.seen.said("remote.errLost")); }
    until("tippen geht wieder", async || phone.hub.write(&t, "!").await.is_ok()).await;
}

/// Der PC startet neu, und in der Lücke wird in ein Terminal getippt, das es danach nicht mehr gibt; oder dort darf man danach nur noch zusehen. Nichts davon kommt an, und alles wird gemeldet
#[tokio::test(flavor = "multi_thread")]
async fn getippt_waehrend_der_pc_neu_startet() {
    let (other, phone) = pair("w.ALL").await;
    let (t, s) = (phone.tag("t"), Arc::new(Screen::default()));
    let refuses = other.js("return w.refuses").await == true;
    let _a = phone.hub.attach(&t, s.clone(), false);
    other.js("w.a.print('t', 'Prompt> ')").await;
    until("Inhalt", async || s.text() == "Prompt> ").await;
    ok(phone.hub.write(&t, "vorher ").await);
    let typed = async || other.js("return w.a.calls.filter((c) => c.method === 'write').map((c) => c.args[1]).join('')").await;

    other.js(format!("w.r.closed = true; w.r.cut(); w.a.hub.update({ID}, {{ share: w.LOOK }})")).await;
    wait(300).await;
    let (a, b) = (phone.hub.write(&t, "git push"), phone.hub.write(&t, "\r"));
    other.js("w.r.closed = false").await;
    assert_eq!((fails(a.await), fails(b.await)), ("remote.errRight".into(), "remote.errRight".into()));
    until("gemeldet", async || phone.seen.lost() == ("git push\r".into(), vec!["remote.errRight".into()])).await;
    other.js(format!("w.a.hub.update({ID}, {{ share: w.ALL }})")).await;
    until("tippen geht wieder", async || phone.hub.write(&t, "dazwischen ").await.is_ok()).await;
    wait(1000).await; // was bis dahin noch nicht ging, meldet sich gebündelt
    phone.seen.unsent.lock().unwrap().clear();

    other.js("w.r.closed = true; w.r.cut(); w.a.ptys = new Map(); w.a.restart()").await;
    wait(300).await;
    let (a, b) = (phone.hub.write(&t, "rm -rf alt"), phone.hub.write(&t, "\r"));
    wait(700).await;
    other.js("w.r.closed = false").await;
    let want = if refuses { "remote.errRefused" } else { "remote.errLost" };
    assert_eq!((fails(a.await), fails(b.await)), (want.to_owned(), want.to_owned()));
    until("gemeldet", async || phone.seen.lost() == ("rm -rf alt\r".into(), vec![want.into()])).await;
    until("nicht mehr da", async || s.aways.load(Relaxed) == 1).await;
    assert_eq!((typed().await, *s.end.lock().unwrap(), s.text()), (json!("vorher dazwischen "), None, "Prompt> ".into()));
    assert_eq!(fails(phone.hub.write(&t, "x").await), "remote.errRefused");
    println!("Werkbank nennt Abgelehntes: {refuses}");
}

/// Was während eines kurzen Abrisses auf- und zugeht, steht danach in der Liste. „Verbunden“ blieb die ganze Zeit stehen
#[tokio::test(flavor = "multi_thread")]
async fn liste_nach_kurzem_abriss() {
    let (other, phone) = pair("w.ALL").await;
    until("Liste", async || *phone.seen.list.lock().unwrap() == ["t"]).await;
    other.js("w.r.closed = true; w.r.cut(); await w.wait(200); w.a.term('neu', 'laden'); w.a.exit('t', 0); w.a.ptys.delete('t'); await w.wait(800); w.r.closed = false").await;
    until("neue Liste", async || *phone.seen.list.lock().unwrap() == ["neu"]).await;
}

/// Ein Auftrag landet nie in einer Freigabe, die niemand erteilt hat: Sie geht vorher auf oder zwischen Einfügen und Enter, und das Handy erfährt es gleich oder spät
#[tokio::test(flavor = "multi_thread")]
async fn auftrag_erteilt_keine_freigabe() {
    let (other, phone) = pair("w.ALL").await;
    let new = other.js("return w.submits").await == true;
    // Ein Claude-Terminal zur Sitzung s1
    other.js("w.a.term('c', 'laden', 's1'); w.a.st = { ...w.a.st, sessions: w.a.st.sessions.map((s) => s.id === 's1' ? { ...s, ptyId: 'c' } : s) }; w.a.ask(false)").await;
    until("Sitzung im Terminal", async || phone.hub.state().sessions.iter().any(|s| s.pty_id.is_some() && s.live.is_some())).await;
    let t = phone.tag("c");
    let waits = |on: bool| phone.hub.state().sessions.iter().all(|s| s.live.as_ref().is_some_and(|l| (l.status == LiveStatus::Waiting) == on));
    let said = |r: Result<Submitted>| match r { Ok(Submitted::Sent) => "sent".to_owned(), Ok(Submitted::Pasted) => "pasted".to_owned(), Err(e) => e.msg.key().to_owned() };
    const PASTED: &str = "\u{1b}[200~Bau\nweiter\u{1b}[201~";
    for (what, before, between, want, want_old) in [
        ("keine Freigabe", "", "", "sent", "sent"),
        ("vorher, bekannt", "w.a.ask(true)", "", "remote.errAsks", "remote.errAsks"),
        ("vorher, das Handy weiß es noch nicht", "w.a.ask(true, 100)", "", "remote.errAsks", "pasted"),
        ("dazwischen", "", "w.a.ask(true)", "pasted", "pasted"),
        // Eine Werkbank bis 1.1.x, deren Meldung zu spät kommt: Das kann nur eine neue verhindern
        ("dazwischen, das Handy erfährt es zu spät", "", "w.a.ask(true, 5000)", "pasted", "sent"),
    ] {
        other.js("w.a.pasted = () => {}; w.a.ask(false); w.a.ptys.get('c').typed = ''; w.a.granted = 0").await;
        until("keine Frage offen", async || waits(false)).await;
        other.js(format!("w.a.pasted = () => {{ {between} }}; {before}")).await;
        if what == "vorher, bekannt" { until("Frage bekannt", async || waits(true)).await; }
        let (got, want) = (said(phone.hub.submit(&t, "Bau\r\nweiter").await), if new { want } else { want_old });
        assert_eq!(got, want, "{what}, neue Werkbank: {new}");
        let typed = match want { "sent" => format!("{PASTED}\r"), "pasted" => PASTED.to_owned(), _ => String::new() };
        assert_eq!(other.js("return w.a.ptys.get('c').typed").await, typed.as_str(), "{what}");
        assert_eq!(other.js("return w.a.granted").await, u64::from(!new && want == "sent" && !between.is_empty()), "{what}");
        until("Meldung da", async || waits(!before.is_empty() || !between.is_empty())).await;
    }
    // Auch ein Enter allein bestätigt nichts
    assert_eq!(said(phone.hub.submit(&t, "").await), "remote.errAsks");
    assert!(!phone.seen.said("remote.errAsks") && !phone.seen.said("remote.errLost"), "das Ergebnis sagt alles");
    // In einer Shell gibt es keine Freigabe, nach der zu sehen wäre: Eine neue Werkbank lehnt ab, ohne zu schreiben
    if new { assert!(phone.hub.submit(&phone.tag("t"), "x").await.is_err()); assert_eq!(other.js("return w.a.ptys.get('t').typed").await, ""); }
    // Nur ansehen erlaubt: Es geht nichts hinaus
    other.js(format!("w.a.ask(false); w.a.ptys.get('c').typed = ''; w.a.hub.update({ID}, {{ share: w.LOOK }})")).await;
    until("nur ansehen", async || said(phone.hub.submit(&t, "x").await) == "remote.errRight").await;
}

/// Zwei Handys sehen dieselbe Frage und antworten fast gleichzeitig. Drüben entscheidet der echte Wächter der Werkbank: Die zweite Taste trifft keine Frage, die ihr Handy noch nicht zeigt
#[tokio::test(flavor = "multi_thread")]
async fn zwei_handys_eine_frage() {
    let (other, one) = pair("w.ALL").await;
    if other.js("return w.asks").await != true { return; }
    let two = Phone::new();
    two.pair(&other, "a", "w.ALL").await;
    two.connected().await;
    other.js("w.a.term('c', 'laden', 's1')").await;
    let (a, b, first, second) = (one.tag("c"), two.tag("c"), Arc::new(Screen::default()), Arc::new(Screen::default()));
    let _seen = (one.hub.attach(&a, first.clone(), false), two.hub.attach(&b, second.clone(), false));
    let said = |r: Result<tokio::time::Instant>| r.map_or_else(|e| e.msg.key().to_owned(), |_| String::new());
    let typed = async || other.js("return w.a.ptys.get('c').typed").await.as_str().unwrap().to_owned();
    until("beide sehen zu", async || other.js("return w.a.ptys.get('c').sinks.size").await == 2).await;
    other.js("w.a.question('c', 1)").await;
    until("Frage 1 auf beiden", async || !one.hub.asked(&a).is_empty() && !two.hub.asked(&b).is_empty()).await;
    assert!(first.text().contains("Frage 1?") && second.text().contains("Frage 1?"), "die Marke kommt erst mit dem Bild");
    let (mine, late) = (one.hub.asked(&a), two.hub.asked(&b));
    assert_eq!(said(one.hub.answer(&a, "1", &mine).await), "");
    // Claude hat die erste Antwort noch nicht verarbeitet, dann steht schon die nächste Frage da
    assert_eq!(said(two.hub.answer(&b, "2", &late).await), "remote.errAsked");
    assert_eq!(said(one.hub.answer(&a, "3", &mine).await), "remote.errAsked", "zweimal getippt");
    other.js("w.a.question('c', 2)").await;
    assert_eq!((said(two.hub.answer(&b, "4", &late).await), typed().await), ("remote.errAsked".into(), "1".into()));
    until("Frage 2 auf beiden", async || one.hub.asked(&a) != mine && two.hub.asked(&b) != late && !one.hub.asked(&a).is_empty() && !two.hub.asked(&b).is_empty()).await;
    let (old, now) = (one.hub.asked(&a), two.hub.asked(&b));
    assert_eq!((said(two.hub.answer(&b, "5", &now).await), typed().await), (String::new(), "15".into()));
    other.js("w.a.question('c', 0)").await;
    until("keine Frage mehr", async || one.hub.asked(&a).is_empty() && two.hub.asked(&b).is_empty()).await;
    assert_eq!((said(one.hub.answer(&a, "6", &old).await), typed().await), ("remote.errAsked".into(), "15".into()));
    assert!(!one.seen.said("remote.errAsked") && !two.seen.said("remote.errAsked"), "das Ergebnis sagt alles");
}

/// Reißt die Leitung irgendwo im Auftrag, kommt er höchstens einmal an, und „abgeschickt“ heißt es nur, wenn das Enter drüben ist
#[tokio::test(flavor = "multi_thread")]
async fn auftrag_ueber_abrisse() {
    let (other, phone) = pair("w.ALL").await;
    other.js("w.a.term('c', 'laden', 's1'); w.a.st = { ...w.a.st, sessions: w.a.st.sessions.map((s) => s.id === 's1' ? { ...s, ptyId: 'c' } : s) }; w.a.ask(false)").await;
    let t = phone.tag("c");
    until("Terminal da", async || phone.hub.write(&t, "").await.is_ok()).await;
    let (mut ends, mut gave_up) = (std::collections::BTreeMap::<String, u32>::new(), vec![]);
    for i in 0..24 {
        phone.works().await;
        other.js(format!("setTimeout(() => w.r.cut(), {})", i * 35)).await;
        let text = format!("Auftrag {i};");
        let from = std::time::Instant::now();
        let got = phone.hub.submit(&t, &text).await;
        let took = from.elapsed();
        wait(400).await;
        let typed = other.js("return w.a.ptys.get('c').typed").await.as_str().unwrap().to_owned();
        let (pastes, enter) = (typed.matches(&text).count(), typed.contains(&format!("{text}\u{1b}[201~\r")));
        assert!(pastes <= 1, "{i}: doppelt");
        let end = match &got { Ok(Submitted::Sent) => "sent", Ok(Submitted::Pasted) => "pasted", Err(e) => e.msg.key() };
        match end { "sent" => assert!(enter, "{i}: {typed:?}"), "pasted" => assert!(pastes == 1 && !enter, "{i}: {typed:?}"), "remote.errLost" => {} _ => assert_eq!(pastes, 0, "{i}: {end}") }
        if end == "remote.errOffline" { gave_up.push(format!("Abriss nach {} ms, aufgegeben nach {took:?}", i * 35)); }
        *ends.entry(end.to_owned()).or_default() += 1;
        phone.connected().await;
    }
    println!("Ausgänge: {ends:?}");
    assert!(ends.contains_key("sent") && ends.len() > 1, "die Abrisse trafen nichts: {ends:?}");
    // Keine Leitung hielt hier lange, und trotzdem gab kein Auftrag das Warten auf die nächste auf
    assert!(gave_up.is_empty(), "{gave_up:?}");
}

/// Abriss mitten im Strom eines Terminals: Am Ende steht genau das da, was drüben gedruckt wurde
#[tokio::test(flavor = "multi_thread")]
async fn terminal_ueber_abrisse() {
    let (other, phone) = pair("w.ALL").await;
    let s = Arc::new(Screen::default());
    let a = phone.hub.attach(&phone.tag("t"), s.clone(), false);
    // Halbe Emojis an den Schnitten, Farben, Zeilen; dazu ein Riss nach einer zufälligen Zahl Bytes
    other.js("let seed = 7; const dice = (n) => (seed = (seed * 48271) % 2147483647) % n; const line = '\\x1b[32mgrün\\x1b[0m 🙂🙂 äöü 0123456789 '.repeat(20) + '\\r\\n'; w.cuts = 0;
        for (let i = 0; i < 400; i++) { const x = i + ': ' + line, at = 1 + dice(x.length - 1); w.a.print('t', x.slice(0, at)); if (i % 40 === 20) { w.r.cutAfter = 1 + dice(20000); w.cuts++; } await w.wait(i % 3); w.a.print('t', x.slice(at)); }".replace('\n', " ")).await;
    let want = other.js("return w.a.ptys.get('t').text").await;
    until("alles da", async || s.text() == want.as_str().unwrap()).await;
    until("Verlauf zu Ende", async || { let n = s.caught.lock().unwrap().len(); n > 0 && n <= 1 + s.resumes.load(Relaxed) }).await;
    assert_eq!(s.resets.load(std::sync::atomic::Ordering::Relaxed), 1, "nach einem Abriss kommt nur, was fehlt");
    // Abhängen und mit resume wiederkommen: nur Neues
    drop(a);
    wait(50).await;
    other.js("w.a.print('t', 'inzwischen')").await;
    let _a = phone.hub.attach(&phone.tag("t"), s.clone(), true);
    until("Neues", async || s.text().ends_with("inzwischen")).await;
    assert_eq!((s.text().len(), s.resets.load(std::sync::atomic::Ordering::Relaxed)), (want.as_str().unwrap().len() + 10, 1));
    // Ohne resume fängt der Bildschirm neu an
    let fresh = Arc::new(Screen::default());
    let _b = phone.hub.attach(&phone.tag("t"), fresh.clone(), false);
    until("ganz", async || fresh.text() == s.text()).await;
    until("Verlauf zu Ende", async || *fresh.caught.lock().unwrap() == [s.text()]).await;
    other.js("w.a.exit('t', 3)").await;
    until("Ende", async || *fresh.end.lock().unwrap() == Some(3) && phone.seen.exits.lock().unwrap().iter().any(|e| e.code == 3 && e.pty_id == phone.tag("t"))).await;
}

/// Eine neue Werkbank nennt ihr System und sagt, bis wohin ein Terminal Verlauf ist, auch wenn es dabei ohne Pause weiterläuft. Bei einer älteren gilt Windows, und das Ende ist geschätzt.
#[tokio::test(flavor = "multi_thread")]
async fn system_und_ende_des_verlaufs() {
    let (other, phone) = pair("w.ALL").await;
    let tells = other.js("return w.tells").await == true;
    println!("Werkbank nennt System und Ende des Verlaufs: {tells}");
    let os = match other.js("return w.system").await.as_str() { Some("darwin") if tells => Os::Macos, Some("linux") if tells => Os::Linux, _ => Os::Windows };
    until("System", async || phone.hub.peers()[0].os == os).await;
    other.js("w.a.print('t', 'früher 🙂 '.repeat(5000)); w.go = true; void (async () => { while (w.go) { w.a.print('t', '🙂neu;'); await w.wait(4); } })()").await;
    wait(100).await;
    for _ in 0..8 {
        let before = other.js("return w.a.ptys.get('t').text").await.as_str().unwrap().to_owned();
        let s = Arc::new(Screen::default());
        let _a = phone.hub.attach(&phone.tag("t"), s.clone(), false);
        until("Verlauf zu Ende", async || !s.caught.lock().unwrap().is_empty()).await;
        let after = other.js("return w.a.ptys.get('t').text").await.as_str().unwrap().to_owned();
        let caught = s.caught.lock().unwrap()[0].clone();
        assert!(caught.starts_with(&before) && after.starts_with(&caught), "{} {} {}", before.len(), caught.len(), after.len());
        until("es läuft weiter", async || s.text().len() > caught.len() + 100).await;
        // Genau dort, wo der erste neue Druck beginnt, und nur einmal
        if tells { assert!(caught.ends_with("neu;")); assert!(caught.len() - before.len() < 250 * "🙂neu;".len(), "geschätzt statt gesagt: {}", caught.len() - before.len()); }
        assert_eq!(s.caught.lock().unwrap().len(), 1);
    }
    other.js("w.go = false").await;
}

/// Wer langsam liest, hält weder die anderen noch die Werkbank auf und verliert nichts
#[tokio::test(flavor = "multi_thread")]
async fn langsames_terminal() {
    let (other, phone) = pair("w.ALL").await;
    other.js("w.a.term('u', 'laden')").await;
    let (slow, quick) = (Arc::new(Screen::default()), Arc::new(Screen::default()));
    *slow.slow.lock().unwrap() = Some(Duration::from_millis(5));
    let _a = (phone.hub.attach(&phone.tag("t"), slow.clone(), false), phone.hub.attach(&phone.tag("u"), quick.clone(), false));
    wait(200).await;
    let start = std::time::Instant::now();
    other.js("for (let i = 0; i < 100; i++) { w.a.print('t', String(i).padEnd(20000, 'x')); if (i % 10 === 0) w.a.print('u', i + ';'); await w.wait(1); }").await;
    until("das flotte ist fertig", async || quick.text().ends_with("90;")).await;
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    ok(phone.hub.write(&phone.tag("u"), "x").await);
    *slow.slow.lock().unwrap() = None;
    let want = other.js("return w.a.ptys.get('t').text").await;
    until("das langsame hat das Ende", async || slow.text().ends_with(&want.as_str().unwrap()[1_900_000..])).await;
}

/* ---------------------------------------------------------------- Dateien und Tunnel */

#[tokio::test(flavor = "multi_thread")]
async fn dateien_mit_bereich() {
    let (other, phone) = pair("w.ALL").await;
    other.js("w.a.asset('f1', 'laden', 'zahlen.bin', w.Buffer.from(Array.from({ length: 1000 }, (_, i) => i % 256)), { type: 'image/png' }); w.a.asset('leer', 'laden', 'leer.txt', w.Buffer.alloc(0), { type: 'text/plain' })").await;
    until("Dateien", async || phone.hub.state().assets.len() == 2).await;
    let id = phone.tag("f1");
    let read = async |range: Option<&str>| {
        let mut f = ok(phone.hub.file(FileKind::Asset, &id, None, range).await);
        let mut b = Vec::new();
        while let Some(c) = ok(f.chunk().await) { b.extend_from_slice(&c); }
        (f.status, f.length, f.content_range, b)
    };
    let all: Vec<u8> = (0..1000).map(|i| (i % 256) as u8).collect();
    assert_eq!(read(None).await, (200, 1000, None, all.clone()));
    assert_eq!(read(Some("bytes=10-19")).await, (206, 10, Some("bytes 10-19/1000".into()), all[10..20].to_vec()));
    assert_eq!(read(Some("bytes=990-")).await, (206, 10, Some("bytes 990-999/1000".into()), all[990..].to_vec()));
    assert_eq!(read(Some("bytes=-5")).await, (206, 5, Some("bytes 995-999/1000".into()), all[995..].to_vec()));
    let (status, length, range, body) = read(Some("bytes=5000-")).await;
    assert_eq!((status, length, range.as_deref(), body.len()), (416, 0, Some("bytes */1000"), 0));
    assert_eq!(ok(phone.hub.file(FileKind::Asset, &id, None, None).await).content_type, "image/png");
    assert_eq!(ok(phone.hub.file(FileKind::Asset, &phone.tag("leer"), None, None).await).length, 0);
    assert!(phone.hub.file(FileKind::Asset, &phone.tag("gibtesnicht"), None, None).await.is_err());
    // Reißt es mittendrin, kommt ein Fehler, nie ein stilles Ende
    other.js("w.a.asset('gross', 'laden', 'gross.bin', w.Buffer.alloc(0), { endless: 50e6 })").await;
    until("große Datei", async || phone.hub.state().assets.len() == 3).await;
    let mut f = ok(phone.hub.file(FileKind::Asset, &phone.tag("gross"), None, None).await);
    let mut n = ok(f.chunk().await).unwrap().len();
    other.js("w.r.cutAfter = 200000").await;
    let e = loop { match f.chunk().await { Ok(Some(c)) => n += c.len(), Ok(None) => panic!("stilles Ende nach {n}"), Err(e) => break e } };
    assert_eq!(e.msg.key(), "remote.errLost");
    phone.connected().await;
    // Fallen lassen bricht drüben ab
    other.js("w.a.made = 0").await;
    let mut f = ok(phone.hub.file(FileKind::Asset, &phone.tag("gross"), None, None).await);
    ok(f.chunk().await);
    drop(f);
    wait(500).await;
    assert!(other.js("return w.a.made").await.as_u64().unwrap() < 5_000_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn hochladen() {
    let (other, phone) = pair("w.ALL").await;
    let (h, p) = (&phone.hub, phone.project());
    let sent = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let s = sent.clone();
    assert_eq!(ok(h.upload(&p, "Büro ü.txt", 5, &b"hallo"[..], move |n| s.store(n, std::sync::atomic::Ordering::Relaxed)).await), "C:\\Werkbank\\Assets\\Büro ü.txt");
    assert_eq!(sent.load(std::sync::atomic::Ordering::Relaxed), 5);
    assert_eq!(other.js("return w.a.got").await, json!([{ "project": "c:\\projects\\laden", "name": "Büro ü.txt", "size": 5, "hash": "d3751d33f9cd5049c4af2b462735457e4d3baf130bcbb87f389e349fbaeb20b9" }]));
    ok(h.upload(&p, "..\\..\\autostart.lnk", 0, tokio::io::empty(), |_| {}).await);
    assert_eq!(other.js("return w.a.got[1].name").await, "autostart.lnk");
    // Kürzer als angekündigt, länger als angekündigt, abgerissen: nie eine halbe Datei als fertige
    assert!(h.upload(&p, "kurz", 10, &b"hallo"[..], |_| {}).await.is_err());
    ok(h.upload(&p, "lang", 3, &b"hallo"[..], |_| {}).await);
    assert_eq!(other.js("return w.a.got[2].size").await, 3);
    other.js("w.r.rate = 2e6").await;
    let slow = h.upload(&p, "weg", 20_000_000, tokio::io::repeat(1), |_| {});
    let (r, ()) = tokio::join!(slow, async { wait(400).await; other.js("w.r.cut(); w.r.rate = 0").await; });
    assert_eq!(fails(r), "remote.errLost");
    phone.connected().await;
    assert_eq!(other.js("return w.a.got.length").await, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn tunnel() {
    let (other, phone) = pair("w.ALL").await;
    let port = other.js("w.port = await w.web(); w.a.set({ apps: [{ id: String(w.port), projectId: w.a.st.projects[0].id, port: w.port, url: `http://localhost:${w.port}/`, title: 'Laden', process: 'node.exe' }] }); return w.port").await.as_u64().unwrap() as u16;
    until("App", async || phone.hub.state().apps.len() == 1).await;
    assert_eq!(phone.hub.state().apps[0].url, format!("http://localhost:{port}/"));
    let run = async || {
        let mut t = ok(phone.hub.tcp(&phone.project(), port).await);
        let data: Vec<u8> = (0..300_000u32).map(|i| ((i * 7) >> 3) as u8).collect();
        let (mut got, want) = (Vec::new(), [b"hallo\n", &data[..]].concat());
        let (mut rx, mut tx) = tokio::io::split(&mut t);
        let send = async { tx.write_all(&data).await.unwrap(); tx.shutdown().await.unwrap(); };
        tokio::join!(send, async { rx.read_to_end(&mut got).await.unwrap(); });
        assert!(got == want, "{} von {}", got.len(), want.len());
    };
    futures_all((0..8).map(|_| run())).await;
    assert_eq!(fails(phone.hub.tcp(&phone.project(), 1).await.map(|_| ())), "remote.errAppGone");
    // Im Stand steht sie noch, doch niemand hebt ab: Beim Leser kommt ein Fehler an und nichts vom Text der Werkbank
    let dead = other.js("const s = w.net.createServer().listen(0, '127.0.0.1'); await new Promise((ok) => s.once('listening', ok)); const { port } = s.address(); await new Promise((ok) => s.close(ok)); w.a.set({ apps: [...w.a.st.apps, { id: String(port), projectId: w.a.st.projects[0].id, port, url: `http://localhost:${port}/`, title: 'Weg', process: 'node.exe' }] }); return port").await.as_u64().unwrap() as u16;
    until("zweite App", async || phone.hub.state().apps.len() == 2).await;
    let mut t = ok(phone.hub.tcp(&phone.project(), dead).await);
    let mut got = Vec::new();
    let e = tokio::time::timeout(Duration::from_secs(20), t.read_to_end(&mut got)).await.expect("hängt").unwrap_err();
    assert_eq!((e.kind(), got.len()), (std::io::ErrorKind::ConnectionRefused, 0));
    // Viele abgebrochene Anfragen, vor und mitten in der Antwort, belegen drüben keine Plätze: Zugleich offen sein dürfen 200
    for i in 0..6 {
        futures_all((0..50).map(|_| async { let mut t = ok(phone.hub.tcp(&phone.project(), port).await); t.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap(); if i % 2 == 1 { t.read_exact(&mut [0; 3]).await.unwrap(); } })).await;
    }
    run().await;
    // Reißt die Leitung, endet auch der Tunnel, statt zu hängen
    let mut t = ok(phone.hub.tcp(&phone.project(), port).await);
    let mut b = [0; 6];
    t.read_exact(&mut b).await.unwrap();
    other.js("w.r.cut()").await;
    let r = tokio::time::timeout(Duration::from_secs(5), t.read(&mut b)).await.expect("hängt");
    assert!(!matches!(r, Ok(n) if n > 0));
}
async fn futures_all<F: Future<Output = ()>>(all: impl Iterator<Item = F>) {
    let mut all: Vec<_> = all.map(Box::pin).collect();
    std::future::poll_fn(|cx| { all.retain_mut(|f| f.as_mut().poll(cx).is_pending()); if all.is_empty() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending } }).await;
}

/* ---------------------------------------------------------------- Kopplung */

#[tokio::test(flavor = "multi_thread")]
async fn kopplung_scheitert_mit_dem_richtigen_grund() {
    let (other, phone) = (Other::start(), Phone::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}')")).await;
    let link = async || other.js("const r = await w.a.hub.invite(w.ALL); return r.link").await.as_str().unwrap().to_owned();
    let last = async || other.js("return w.a.toasts.pop() ?? ''").await;
    // Ein Mensch sagt Nein: hier, drüben
    phone.join(&other, "a", "w.ALL").await;
    assert_eq!(phone.hub.pairing().unwrap().peer_name, "Büro-PC");
    phone.hub.confirm(false);
    until("Meldung drüben", async || last().await == "remote.errPairDiffers").await;
    phone.join(&other, "a", "w.ALL").await;
    other.js("w.a.hub.confirm(false)").await;
    until("Meldung hier", async || phone.seen.said("remote.errPairDiffers") && phone.hub.pairing().is_none()).await;
    // Abbrechen: hier, drüben. Beide Male liest die andere Seite den Grund
    phone.join(&other, "a", "w.ALL").await;
    phone.hub.cancel_pairing();
    until("Absage drüben", async || last().await == "remote.errPairDeclined").await;
    phone.join(&other, "a", "w.ALL").await;
    other.js("w.a.hub.cancelPairing()").await;
    until("Absage hier", async || phone.seen.said("remote.errPairDeclined") && phone.hub.pairing().is_none()).await;
    // Ein verbrauchter Link, ein veralteter, ein PC, der nicht da ist
    let used = phone.join(&other, "a", "w.ALL").await;
    phone.hub.cancel_pairing();
    until("wieder frei", async || other.js("return w.a.hub.state().pairing").await == Value::Null).await;
    let e = fails(phone.hub.join(&used).await);
    assert!(["remote.errLinkExpired", "remote.errLinkUsed", "remote.errInviterAway"].contains(&&*e), "{e}");
    let gone = link().await;
    other.js("w.a.hub.enable(false)").await;
    let e = fails(phone.hub.join(&gone).await);
    assert!(["remote.errLinkExpired", "remote.errInviterAway"].contains(&&*e), "{e}");
    other.js("w.a.hub.enable(true)").await;
    // Falsches Geheimnis: Der Proxy oder sonst jemand hat den Link verändert
    let l = link().await;
    let at = l.find('#').unwrap() + 40;
    let bad = format!("{}{}{}", &l[..at], if &l[at..=at] == "A" { "B" } else { "A" }, &l[at + 1..]);
    assert_eq!(fails(phone.hub.join(&bad).await), "remote.errPairProof");
    // Nichts ist gespeichert, und mit einem frischen Link geht es
    assert_eq!((phone.hub.peers().len(), other.js("return w.a.hub.state().peers.length").await), (0, json!(0)));
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    assert_eq!(fails(phone.hub.check_link(&link().await)), "remote.errAlready");
}

/// Das letzte Wort der Werkbank geht verloren: Sie hat gespeichert, wir wissen es nicht. Die erste Verbindung klärt es.
#[tokio::test(flavor = "multi_thread")]
async fn ungewiss_gespeichert() {
    let (other, phone) = (Other::start(), Phone::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}'); w.a.set({{ projects: [w.project('laden')] }})")).await;
    phone.join(&other, "a", "w.ALL").await;
    phone.hub.confirm(true);
    wait(200).await;
    other.js("w.r.mute = true; w.a.hub.confirm(true); await w.wait(200); w.r.cut(); w.r.mute = false").await;
    until("ungewiss gemerkt", async || phone.hub.pairing().is_none() && phone.hub.peers().len() == 1).await;
    phone.connected().await;
    until("Stand da", async || phone.hub.state().projects.len() == 1).await;
    let phone = phone.restart();
    phone.connected().await;
    assert_eq!(other.js("return w.a.hub.state().peers.length").await, 1);
}
/// Umgekehrt: Wir sagten Ja, die Werkbank hat nicht gespeichert. Nach einer Minute verschwindet der Eintrag mit einer Meldung.
#[tokio::test(flavor = "multi_thread")]
async fn ungewiss_nicht_gespeichert() {
    let (other, phone) = (Other::start(), Phone::new());
    other.js(format!("w.r = await w.road('{CODE}'); w.a = await w.pc('Büro-PC', w.r, '{CODE}')")).await;
    phone.join(&other, "a", "w.ALL").await;
    phone.hub.confirm(true);
    wait(200).await;
    other.js("w.r.cut()").await;
    until("ungewiss gemerkt", async || phone.hub.pairing().is_none() && phone.hub.peers().len() == 1).await;
    assert_ne!(phone.status(), PeerStatus::Connected);
    for _ in 0..100 { if phone.hub.peers().is_empty() { break; } wait(1000).await; }
    assert!(phone.hub.peers().is_empty() && phone.seen.said("remote.statusPairUndone"));
}

/* ---------------------------------------------------------------- Verwaltung */

/// Trennen erreicht die andere Seite auch, wenn sie gerade aus ist. Kennt die Werkbank drüben oder der Proxy noch keine Beweise, bleibt es hier bei „Laut Proxy getrennt“
#[tokio::test(flavor = "multi_thread")]
async fn trennen() {
    let (other, phone) = pair("w.ALL").await;
    let (far, proxy) = (other.js("return w.proves.werkbank").await == true, other.js("return w.proves.proxy").await == true);
    println!("Beweise: Werkbank {far}, Proxy {proxy}");
    other.js(format!("w.a.hub.remove({ID})")).await;
    if far && proxy { until("hier als getrennt", async || phone.status() == PeerStatus::Removed && phone.hub.state().projects.is_empty()).await; }
    else {
        until("hier im Zweifel", async || phone.hub.peers()[0].said_removed).await;
        wait(500).await;
        assert!(phone.status() == PeerStatus::Offline && !phone.hub.state().projects.is_empty() && !phone.seen.said("remote.statusRemoved"), "nichts gelöscht");
        let phone = &phone;
        phone.pair(&other, "a", "w.ALL").await; // Ein neuer Link ersetzt die alte Kopplung
        phone.connected().await;
        assert!(phone.hub.peers().len() == 1 && !phone.hub.peers()[0].said_removed);
        other.js(format!("w.a.hub.remove({ID})")).await;
        until("wieder im Zweifel", async || phone.hub.peers()[0].said_removed).await;
    }
    phone.hub.remove_peer(&phone.hub.peers()[0].id);
    assert!(phone.hub.peers().is_empty());
    // Noch einmal koppeln; jetzt trennt das Handy, während der PC aus ist
    phone.pair(&other, "a", "w.ALL").await;
    phone.connected().await;
    other.js("w.a.hub.close()").await;
    until("offline", async || phone.status() == PeerStatus::Offline).await;
    assert!(phone.hub.state().projects[0].offline && !phone.hub.state().sessions.is_empty(), "der letzte Stand bleibt lesbar");
    phone.hub.remove_peer(&phone.hub.peers()[0].id);
    // Der Abschied überlebt auch, dass die App sofort beendet wird
    let phone = phone.restart();
    wait(1500).await;
    other.js("w.a.make(); w.a.hub.start()").await;
    let known = if far && !proxy { "p.saidRemoved && p.status === 'offline'" } else { "p.status === 'getrennt'" };
    until("drüben getrennt", async || other.js(format!("return w.a.hub.state().peers.every((p) => {known})")).await == true).await;
    assert!(phone.hub.peers().is_empty());
    let left = std::fs::read_dir(&phone.dir).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().starts_with("stand-")).count();
    assert_eq!(left, 0, "vom Getrennten bleibt nichts liegen");
}

/// Zwei PCs an zwei Proxys, einer offen, einer mit Code
#[tokio::test(flavor = "multi_thread")]
async fn zwei_pcs_an_zwei_proxys() {
    let (other, phone) = pair("w.ALL").await;
    other.js("w.r2 = await w.road(); w.b = await w.pc('Laptop', w.r2); w.b.term('t', 'laden'); w.b.set({ projects: [w.project('laden', { lastActivity: 5000 })], sessions: [w.session('s1', 'laden', { title: 'auf dem Laptop', lastActivity: 5000 })] })").await;
    phone.pair(&other, "b", "w.LOOK").await;
    until("beide", async || phone.hub.peers().iter().filter(|p| p.status == PeerStatus::Connected).count() == 2 && phone.hub.state().projects.len() == 2).await;
    let (s, peers) = (phone.hub.state(), phone.hub.peers());
    let of = |name: &str| peers.iter().find(|p| p.name == name).unwrap();
    assert_eq!((&*s.sessions[0].title, s.sessions.len()), ("auf dem Laptop", 3), "nach letzter Tätigkeit gemischt");
    assert_eq!(peer_of(&s.sessions[0].id), of("Laptop").key);
    let found = ok(phone.hub.call("search", json!(["wort"])).await);
    assert_eq!(found.as_array().unwrap().iter().map(|f| f["text"].as_str().unwrap()).collect::<Vec<_>>(), ["wort auf Büro-PC", "wort auf Laptop"]);
    assert_eq!(fails(phone.hub.call("moveSession", json!([s.sessions[0].id, with_peer(&of("Büro-PC").key, "c:\\projects\\laden")])).await), "remote.errMixed");
    assert_eq!(fails(phone.hub.write(&with_peer(&of("Laptop").key, "t"), "x").await), "remote.errRight");
    ok(phone.hub.write(&with_peer(&of("Büro-PC").key, "t"), "x").await);
    // Einer fällt aus, der andere merkt nichts davon
    other.js("w.r2.closed = true; w.r2.cut()").await;
    until("Laptop weg", async || phone.hub.peers().iter().any(|p| p.name == "Laptop" && p.status != PeerStatus::Connected)).await;
    assert_eq!(ok(phone.hub.call("search", json!(["wort"])).await).as_array().unwrap().len(), 1);
    other.js("w.r2.closed = false").await;
    until("Laptop wieder da", async || phone.hub.peers().iter().all(|p| p.status == PeerStatus::Connected)).await;
}

/// Hintergrund: Dort hält die App keine Leitung. Zurück im Vordergrund geht es sofort weiter.
#[tokio::test(flavor = "multi_thread")]
async fn hintergrund_und_netzwechsel() {
    let (other, phone) = pair("w.ALL").await;
    let s = Arc::new(Screen::default());
    let _a = phone.hub.attach(&phone.tag("t"), s.clone(), false);
    other.js("w.a.print('t', 'vorher ')").await;
    until("vorher", async || s.text() == "vorher ").await;
    phone.hub.pause();
    until("drüben offline", async || other.js("return w.a.hub.state().peers[0].status").await != "verbunden").await;
    other.js("w.a.print('t', 'währenddessen '); w.r.count = 0; w.a.set({ sessions: [w.session('neu', 'laden')] })").await;
    wait(1500).await;
    let start = std::time::Instant::now();
    phone.hub.resume();
    phone.connected().await;
    until("Rest", async || s.text() == "vorher währenddessen " && phone.hub.state().sessions.len() == 1).await;
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    assert_eq!(s.resets.load(std::sync::atomic::Ordering::Relaxed), 1);
    // Netz weg ohne Abschied (WLAN aus): Die Leitung ist tot, sieht aber offen aus. Der Hinweis vom System klärt es in Sekunden statt Minuten
    other.js("w.r.mute = true").await;
    wait(100).await;
    phone.hub.network_changed();
    other.js("await w.wait(300); w.r.mute = false; w.r.cut()").await;
    let start = std::time::Instant::now();
    other.js("w.a.print('t', 'danach')").await;
    until("danach", async || s.text() == "vorher währenddessen danach").await;
    assert!(start.elapsed() < Duration::from_secs(12), "{:?}", start.elapsed());
}

/// Proxy und Werkbank starten neu, während das Handy zusieht
#[tokio::test(flavor = "multi_thread")]
async fn neustart_von_proxy_und_werkbank() {
    let (other, phone) = pair("w.ALL").await;
    other.js("await w.r.restart()").await;
    until("Aufruf geht", async || phone.hub.call("history", json!([phone.tag("s1")])).await.is_ok()).await;
    other.js("w.a.restart(); w.a.set({ sessions: [w.session('s9', 'laden')] })").await;
    until("neuer Stand", async || phone.hub.state().sessions.len() == 1 && phone.status() == PeerStatus::Connected).await;
    // App-Start ohne Netz: Der letzte Stand ist sofort da
    other.js("w.r.closed = true; w.r.cut()").await;
    let phone = phone.restart();
    assert_eq!((phone.hub.state().sessions.len(), phone.hub.state().projects[0].offline), (1, true));
    assert_eq!(fails(phone.hub.call("history", json!([phone.tag("s1")])).await), "remote.errOffline");
    other.js("w.r.closed = false").await;
    phone.connected().await;
}
