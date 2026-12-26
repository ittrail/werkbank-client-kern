//! Prüfwerte aus dem TypeScript-Code (`pruefwerte.json`, geschrieben von `pruefung/vektoren.ts`) und Eigenschaften, die für jeden Müll von außen gelten müssen.
use std::{collections::HashMap, sync::{Arc, LazyLock}, time::Duration};

use proptest::prelude::*;
use serde_json::{Value, json};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, sync::oneshot};
use tokio_util::sync::CancellationToken;

use crate::{ident::*, pairing::*, proto::{self, Proxy}, routes, state::*, store::Store, wire::{Joiner, mend}, *};

static WERTE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../pruefwerte.json")).expect("pruefwerte.json"));
fn all(k: &str) -> &'static Vec<Value> { WERTE[k].as_array().unwrap() }
fn str(v: &Value) -> &str { v.as_str().unwrap() }
fn hex(v: &Value) -> Vec<u8> { (0..str(v).len() / 2).map(|i| u8::from_str_radix(&str(v)[2 * i..2 * i + 2], 16).unwrap()).collect() }
fn arr<const N: usize>(b: &[u8]) -> [u8; N] { b.try_into().unwrap() }
fn dev(v: &Value) -> DeviceId { DeviceId::parse(str(v)).unwrap() }
fn pem(v: &Value) -> rustls::pki_types::CertificateDer<'static> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(str(v).lines().filter(|l| !l.starts_with('-')).collect::<String>()).unwrap().into()
}
fn folder(name: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("wb-leitung-{}-{name}", std::process::id())); let _ = std::fs::remove_dir_all(&d); d }

/* ---------------------------------------------------------------- Prüfwerte */

#[test]
fn kennung_und_unterschrift() {
    for v in all("ids") {
        let id = DeviceId::from_bytes(arr(&hex(&v["bytes"])));
        assert_eq!((id.to_string(), DeviceId::parse(str(&v["id"]))), (str(&v["id"]).to_owned(), Some(id)));
    }
    for bad in ["", "a", &"a".repeat(51), &"a".repeat(53), &format!("{}b", "a".repeat(51)), &"A".repeat(52), &"1".repeat(52), &"ä".repeat(26)] { assert_eq!(DeviceId::parse(bad), None, "{bad}"); }
    let cert = pem(&WERTE["cert"]["pem"]);
    assert_eq!(DeviceId::of_spki(&spki_of(&cert).unwrap()), Some(dev(&WERTE["cert"]["id"])));
    let p = &WERTE["pack"];
    assert_eq!(pack(&p["parts"].as_array().unwrap().iter().map(|x| str(x).as_bytes()).collect::<Vec<_>>()), hex(&p["hex"]));
    // Unterschrift aus TypeScript, geprüft über dieselben verpackten Teile wie beim eigenen Unterschreiben
    let (s, key) = (&WERTE["signature"], spki_of(&pem(&WERTE["signature"]["cert"])).unwrap());
    let mut parts: Vec<&[u8]> = vec![b"werkbank-signatur-1", str(&s["purpose"]).as_bytes()];
    parts.extend(s["data"].as_array().unwrap().iter().map(|x| str(x).as_bytes()));
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &key[26..]).verify(&pack(&parts), &hex(&s["sig"])).unwrap();
    // und die eigene, geprüft auf demselben Weg
    let me = Identity::load(Arc::new(SoftKey::new(Duration::ZERO)), None).unwrap();
    let sig = me.sign_for(str(&s["purpose"]), &parts[2..]).unwrap();
    let spki = spki_of(&me.cert().to_vec().into()).unwrap();
    assert_eq!(DeviceId::of_spki(&spki), Some(me.id));
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &spki[26..]).verify(&pack(&parts), &sig).unwrap();
}
#[test]
fn zugangscode() {
    let a = &WERTE["access"];
    assert_eq!(b64(&access_proof(str(&a["code"]), str(&a["host"]), str(&a["nonce"]), str(&a["id"]))), str(&a["proof"]));
    assert_eq!(str(&a["proof"]), "avMCw8w2N5F2jAtb8doN47ACvrWal3Rwz619nP9tlMw", "wie in SCHNITTSTELLE.md");
    for v in all("codes") { assert_eq!(is_access_code(str(&v["c"])), v["ok"] == true, "{}", v["c"]); }
}
#[test]
fn einladungslinks() {
    let me = dev(&WERTE["me"]);
    for v in all("links") {
        let text = str(&v["text"]);
        let got = match read_link(text, Some(&me)) {
            Ok(i) => json!({ "ok": { "proxy": i.proxy.origin(), "invite": i.invite, "secret": i.secret.iter().map(|b| format!("{b:02x}")).collect::<String>(), "peer": i.peer.to_string(), "code": i.code } }),
            Err(e) => json!({ "e": match e { PairError::Broken => "kaputt", PairError::TooNew => "zuNeu", PairError::Own => "eigene", _ => "?" } }),
        };
        assert_eq!(got, v["r"], "{}", &text[..text.len().min(400)]);
    }
}
#[test]
fn namen_und_adressen() {
    for v in all("names") { assert_eq!(clean_name(str(&v["n"])), str(&v["r"]), "{}", v["n"]); }
    for v in all("files") { assert_eq!(routes::safe_name(str(&v["n"])), str(&v["r"]), "{}", v["n"]); }
    for v in all("rels") { assert_eq!(routes::is_rel(str(&v["n"])), v["r"] == true, "{}", v["n"]); }
    for v in all("proxies") {
        let p = Proxy::parse(str(&v["p"]));
        assert_eq!((p.as_ref().map(Proxy::origin), p.as_ref().map(Proxy::host)), (v["r"].as_str(), v["host"].as_str()), "{}", v["p"]);
    }
}

/// Spielt den Einladenden nach, wie er in TypeScript geantwortet hat, und vergleicht die Ziffern
#[tokio::test]
async fn kopplung_wie_in_typescript() {
    let t = &WERTE["talk"];
    let (a, b, from_a, from_b, secret) = (dev(&t["a"]), dev(&t["b"]), hex(&t["fromA"]), hex(&t["fromB"]), arr::<32>(&hex(&t["secret"])));
    let msg = |b: &[u8]| { let n = usize::from(u16::from_be_bytes([b[1], b[2]])); (b[0], b[3..3 + n].to_vec(), b[3 + n..].to_vec()) };
    let ((_, join, rest), (_, invite, _)) = (msg(&from_b), msg(&from_a));
    let (_, reveal, _) = msg(&rest);
    assert_eq!(join[..32], proof(&secret, "beitritt", &a, &b));
    assert_eq!(invite[..32], proof(&secret, "einladung", &a, &b));
    assert_eq!(join[32..64], commit(&a, &b, &arr(&reveal)));
    assert_eq!(digits(&a, &b, &invite[32..64], &arr(&reveal)), str(&t["digits"]));
    let mut names = [clean_name(std::str::from_utf8(&join[64..]).unwrap()), clean_name(std::str::from_utf8(&invite[64..]).unwrap())];
    names.sort();
    assert_eq!(names.to_vec(), t["names"].as_array().unwrap().iter().map(|x| str(x).to_owned()).collect::<Vec<_>>());
}

/// Was die Unterschiede in TypeScript ergeben, muss auch hier herauskommen
#[test]
fn staende() {
    let mut runs: Vec<&Vec<Value>> = all("runs").iter().map(|r| r.as_array().unwrap()).collect();
    runs.push(all("junk"));
    for (n, run) in runs.into_iter().enumerate() {
        let (mut s, mut indexing) = (State::default(), 1.0);
        for (i, step) in run.iter().enumerate() {
            s = apply(&s, &mut indexing, &step["d"].to_string());
            let mut want = serde_json::to_value(&s).unwrap();
            for (k, v) in step["after"].as_object().unwrap() { if k != "indexing" { want[k] = v.clone(); } }
            let want: State = serde_json::from_value(want).unwrap();
            macro_rules! each { ($($f:ident)*) => { $(assert_eq!(s.$f, want.$f, "Lauf {n}, Schritt {i}: {}", step["d"]);)* } }
            each!(projects sessions assets links sites contacts apps scripts meetings plans accounts);
            assert_eq!(Some(indexing), step["after"]["indexing"].as_f64(), "Lauf {n}, Schritt {i}");
        }
    }
}
/// Wie `join` in werkbank/src/shared/verbrauch.ts
#[test]
fn konten_verschiedener_pcs() {
    let l = |kind, used, resets, at| Limit { kind, used, resets, at };
    let a = |id: &str, name: &str, limits: Vec<Limit>| Account { id: id.into(), name: name.into(), plan: "Max".into(), limits, on: vec!["luege".into()] };
    let (five, week, now) = (LimitKind::FiveHour, LimitKind::SevenDay, 1_000_000_000);
    let one = a("a", "", vec![l(week, 30.0, now + 9, now - 5), l(five, 10.0, now + 9, now - 5)]);
    // Jünger, eines davon schon abgelaufen, und eine Uhr, die einen Tag vorgeht
    let two = a("a", "Büro", vec![l(five, 20.0, now + 9, now - 1), l(week, 99.0, now, now - 1)]);
    let ahead = a("a", "Falsch", vec![l(week, 77.0, now + 9, now + 86_400_000)]);
    let over = a("b", "", vec![l(five, 50.0, now - 1, now - 9)]);
    let got = state::join_accounts([("p1", &one), ("p2", &two), ("p3", &ahead), ("p1", &over)].into_iter(), now);
    assert_eq!(got, [Account { id: "a".into(), name: "Büro".into(), plan: "Max".into(), limits: vec![l(five, 20.0, now + 9, now - 1), l(week, 30.0, now + 9, now - 5)], on: vec!["p1".into(), "p2".into(), "p3".into()] }]);
    // Ein PC behauptet, wo sein Konto benutzt wird: Das weiß nur, wer es empfängt
    let s = apply(&State::default(), &mut 1.0, r#"{"accounts":[{"id":"abcdef0123456789","name":"x\u001b","plan":"Max","on":["p9"],"limits":[{"kind":"mond","used":1,"resets":2,"at":3},{"kind":"five_hour","used":5000,"resets":2.5,"at":3}]},{"id":"<b>","name":"","plan":"","limits":[]}]}"#);
    assert_eq!(*s.accounts, [Account { id: "abcdef0123456789".into(), name: "x".into(), plan: "Max".into(), limits: vec![l(five, 1000.0, 2, 3)], on: vec![] }]);
    assert!(Arc::ptr_eq(&s.accounts, &apply(&s, &mut 1.0, r#"{"accounts":"nichts"}"#).accounts));
    assert!(apply(&s, &mut 1.0, r#"{"accounts":[]}"#).accounts.is_empty());
}
#[test]
fn aufrufe_und_antworten() {
    for v in all("calls") {
        let (r, args) = (routes::route(str(&v["method"])).unwrap(), v["args"].as_array().unwrap());
        let Some(want) = v["r"]["ok"].as_array() else {
            let peers = routes::peers_in(r, args);
            // „gemischt“: Kennungen zweier PCs in einem Aufruf an einen. Das merkt die Verwaltung an der Zahl der Gegenstellen
            if v["r"]["e"] == "gemischt" { assert!(r.to == routes::To::One && peers.len() > 1, "{v}"); } else { assert!(peers.iter().any(|p| routes::args_for(r, args, p).is_err()), "{v}"); }
            continue;
        };
        for w in want { assert_eq!(Value::Array(routes::args_for(r, args, str(&w["peer"])).unwrap()), w["args"], "{v}"); }
        if !matches!(r.to, routes::To::All(_)) { let mut at = routes::peers_in(r, args); at.sort(); assert_eq!(at, want.iter().map(|w| str(&w["peer"]).to_owned()).collect::<Vec<_>>(), "{v}"); }
    }
    for v in all("replies") {
        let r = routes::route(str(&v["method"])).unwrap();
        let got = routes::tag(r.result.as_ref().unwrap(), "abcdefghij", v["value"].clone());
        assert_eq!(got.as_ref(), v["r"].get("ok"), "{v}");
    }
}

/* ---------------------------------------------------------------- Mischen */

#[test]
fn unveraendertes_bleibt_dasselbe() {
    let raw = |title: &str| json!({ "projects": { "set": [{ "id": "p", "name": "P", "root": "C:\\p", "dirs": [], "hue": 3, "mark": "P", "pinned": true, "hidden": false, "lastActivity": 5 }] },
        "sessions": { "set": [{ "id": "a", "projectId": "p", "title": title, "live": { "status": "busy", "where": "hier", "startedAt": 1, "statusAt": 1 }, "ptyId": "t" }, { "id": "b", "projectId": "p", "title": "B" }, { "id": "c", "projectId": "fremd", "title": "C" }] } }).to_string();
    let whose = |off| Whose { key: "aaaaaaaaaa".into(), id: "a".repeat(52), off, level: Some(Level::Work) };
    let (mut m, mut n) = (Mixer::default(), 1.0);
    let one = Arc::new(apply(&State::default(), &mut n, &raw("A")));
    let first = m.mix(&[Part { whose: whose(false), state: one.clone() }], &HashMap::new());
    assert_eq!((first.sessions.len(), first.projects[0].pinned, first.projects[0].hue), (2, false, 3), "Sitzungen ohne Projekt fallen weg, angeheftet wird je Gerät");
    let same = m.mix(&[Part { whose: whose(false), state: Arc::new(reuse(&one, apply(&State::default(), &mut n, &raw("A")))) }], &HashMap::new());
    assert!(Arc::ptr_eq(&first, &same));
    let next = m.mix(&[Part { whose: whose(false), state: Arc::new(reuse(&one, apply(&State::default(), &mut n, &raw("neu")))) }], &HashMap::new());
    let find = |s: &State, id: &str| s.sessions.iter().find(|x| bare(&x.id) == id).unwrap().clone();
    assert!(Arc::ptr_eq(&find(&first, "b"), &find(&next, "b")) && Arc::ptr_eq(&first.projects, &next.projects));
    assert_eq!(find(&next, "a").title, "neu");
    let off = m.mix(&[Part { whose: whose(true), state: one }], &HashMap::from([(with_peer("aaaaaaaaaa", "p"), Look { hue: Some(9), pinned: true, hidden: false })]));
    assert_eq!((off.projects[0].offline, off.projects[0].hue, off.projects[0].pinned, find(&off, "a").live.is_none(), find(&off, "a").pty_id.clone()), (true, 9, true, true, None));
}

/// Limit und Zeitpläne: Unbekanntes von einer neueren Werkbank, ein Stand von vor diesen Feldern und was bleibt, wenn der PC weg ist
#[test]
fn limit_und_zeitplaene() {
    let raw = json!({ "projects": { "set": [{ "id": "p", "name": "P", "root": "C:\\p", "dirs": [], "hue": 3, "mark": "P", "pinned": true, "hidden": false, "lastActivity": 5 }] },
        "sessions": { "set": [
            { "id": "a", "projectId": "p", "title": "A", "limit": { "kind": "five_hour", "resets": 20.5, "at": 10, "again": 30.5 } }, { "id": "b", "projectId": "p", "title": "B", "limit": { "kind": "seven_day", "resets": 20, "at": 10 } },
            { "id": "c", "projectId": "p", "title": "C", "limit": { "kind": "monat", "resets": 20, "at": 10 } }, { "id": "d", "projectId": "p", "title": "D", "limit": 5 }] },
        "plans": { "set": [
            { "id": "aus", "projectId": "p", "title": "A", "prompt": "x", "time": "07:00", "repeat": "taeglich", "days": [], "date": "", "on": false, "next": 0, "runs": [] },
            { "id": "spaet", "projectId": "p", "title": "B", "prompt": "x\u{1b}y", "time": "23:59", "repeat": "woechentlich", "days": [1, 9, "x"], "date": "", "on": true, "next": 90, "neu": 1, "runs": [
                { "at": 5, "result": "fehlgeschlagen", "sessionId": "a", "why": { "k": "plan.trust", "p": { "dir": "C:\\p", "n": 2 } } }, { "at": 4, "result": "vertagt", "why": { "k": "boese.x" } }, 5] },
            { "id": "frueh", "projectId": "p", "title": "C", "prompt": "x", "time": "00:00", "repeat": "monatlich", "days": [], "date": "2026-12-24", "on": true, "next": 80, "runs": [] },
            { "id": "zeit", "projectId": "p", "title": "", "prompt": "", "time": "24:00", "repeat": "taeglich", "days": [], "date": "", "on": true, "next": 1, "runs": [] },
            { "id": "tag", "projectId": "p", "title": "", "prompt": "", "time": "12:00", "repeat": "einmal", "days": [], "date": "24.12.2026", "on": true, "next": 1, "runs": [] }] } }).to_string();
    let one = Arc::new(apply(&State::default(), &mut 1.0, &raw));
    let limits: Vec<_> = one.sessions.iter().map(|s| s.limit.as_ref().map(|l| (l.kind, l.resets, l.again))).collect();
    assert_eq!(limits, [Some((LimitKind::FiveHour, 20, Some(30))), Some((LimitKind::SevenDay, 20, None)), None, None]);
    for off in [false, true] {
        let whose = Whose { key: "aaaaaaaaaa".into(), id: "a".repeat(52), off, level: Some(Level::View) };
        let s = Mixer::default().mix(&[Part { whose, state: one.clone() }], &HashMap::new());
        assert_eq!(s.plans.iter().map(|p| bare(&p.id)).collect::<Vec<_>>(), ["frueh", "spaet", "aus"], "der nächste zuerst, ohne unmögliche Zeiten");
        let p = &s.plans[1];
        assert_eq!((&*p.id, &*p.project_id, &*p.prompt, &p.days[..], p.runs[0].session_id.as_deref()), ("@aaaaaaaaaa~spaet", "@aaaaaaaaaa~p", "xy", &[1, 7, 1][..], Some("@aaaaaaaaaa~a")));
        let why = Msg::Key { k: "plan.trust".into(), p: vec![("dir".into(), "C:\\p".into()), ("n".into(), Param::Number(2.0))] };
        assert_eq!(p.runs.iter().map(|r| (r.result, r.why.clone())).collect::<Vec<_>>(), [(Outcome::Failed, Some(why)), (Outcome::Skipped, None)]);
        assert_eq!(s.plans[0].repeat, Repeat::Once);
        assert_eq!(s.sessions.iter().filter(|s| s.limit.is_some()).count(), 2);
    }
    // So liegt er auf dem Gerät, und so lag er dort, bevor es Zeitpläne gab
    let mut v = serde_json::to_value(&*one).unwrap();
    assert_eq!(serde_json::from_value::<State>(v.clone()).unwrap(), *one);
    v.as_object_mut().unwrap().remove("plans");
    assert_eq!(serde_json::from_value::<State>(v).unwrap(), State { plans: Default::default(), ..(*one).clone() });
}
/// Wie `beste` in werkbank/src/remote/routes.ts
#[test]
fn fundstellen_mehrerer_pcs() {
    let day = 86_400_000_i64;
    let hits = |l: &[(&str, i64, bool)]| Value::Array(l.iter().map(|(t, at, exact)| json!({ "text": t, "at": at * day, "exact": exact })).collect());
    let got = routes::join(routes::Join::Best, vec![hits(&[("a", 50, false), ("b", 25, true)]), Value::Null, hits(&[("c", 54, false), ("d", 1, true)])]);
    assert_eq!(got.as_array().unwrap().iter().map(|h| str(&h["text"])).collect::<Vec<_>>(), ["b", "c", "a", "d"]);
    let many = hits(&[("x", 1, false); 60]);
    assert_eq!(routes::join(routes::Join::Best, vec![many.clone(), many]).as_array().unwrap().len(), 80);
}

/* ---------------------------------------------------------------- Ablage */

#[test]
fn ablage() {
    let dir = folder("ablage");
    let s = Store::new(&dir, &[1; 32]).unwrap();
    assert_eq!(s.read("a").unwrap(), None);
    s.write("a", b"eins").unwrap();
    s.write("a", b"zwei").unwrap();
    assert_eq!(s.read("a").unwrap().unwrap(), b"zwei");
    let file = std::fs::read(dir.join("a")).unwrap();
    assert!(!file.windows(4).any(|w| w == b"zwei"));
    // Unter anderem Namen, mit anderem Schlüssel, verändert, abgeschnitten: jedes Mal beiseite gelegt, nie gelesen
    let mut bad = vec![(file[..].to_vec(), 1u8, "b"), (file.clone(), 2, "a"), (Vec::new(), 1, "a"), (b"WBK1".to_vec(), 1, "a")];
    for i in 0..file.len() { let mut f = file.clone(); f[i] ^= 1; bad.push((f, 1, "a")); }
    for n in 0..file.len() { bad.push((file[..n].to_vec(), 1, "a")); }
    for (data, key, name) in bad {
        let s = Store::new(&dir, &[key; 32]).unwrap();
        std::fs::write(dir.join(name), &data).unwrap();
        assert_eq!(s.read(name).unwrap(), None);
        assert!(!dir.join(name).exists());
    }
    assert!(std::fs::read_dir(&dir).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with("a.defekt-")));
    std::fs::remove_dir_all(&dir).unwrap();
}

/* ---------------------------------------------------------------- Müll von außen */

/// JSON, das fast passt: bekannte Namen, unpassende Werte
pub(crate) fn junk() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null), any::<bool>().prop_map(Value::from), any::<i64>().prop_map(Value::from), any::<f64>().prop_map(Value::from), ".{0,20}".prop_map(Value::from), "[a-z2-7]{52}".prop_map(Value::from), "@[a-z]{10}~.{0,5}".prop_map(Value::from), "https?://[a-z:/@#?.0-9]{0,20}".prop_map(Value::from),
        prop::sample::select(vec!["frage", "da", "leitung", "ok", "fehler", "anwesend", "offline", "claude", "busy", "hier"]).prop_map(Value::from),
    ];
    let name = prop::sample::select(vec!["t", "id", "ids", "n", "v", "nonce", "key", "da", "code", "projects", "sessions", "assets", "links", "sitebin", "contacts", "apps", "scripts", "meetings", "plans", "runs", "why", "limit", "again", "can", "indexing", "set", "del", "order", "projectId", "name", "url", "port", "live", "status", "at", "audio", "file", "ok", "k", "p", "error", "turns"]);
    leaf.prop_recursive(5, 60, 6, move |x| prop_oneof![prop::collection::vec(x.clone(), 0..6).prop_map(Value::from), prop::collection::vec((name.clone(), x), 0..8).prop_map(|l| Value::Object(l.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()))])
}
/// JSON.stringify macht aus halben Zeichen `\udXXX`
fn js_json(u: &[u16], all: bool) -> String {
    let mut out = String::from("\"");
    for c in char::decode_utf16(u.iter().copied()) {
        match c {
            Ok(c) if all || c < ' ' => for x in c.encode_utf16(&mut [0; 2]) { out += &format!("\\u{x:04x}"); },
            Ok(c @ ('"' | '\\')) => { out.push('\\'); out.push(c); }
            Ok(c) => out.push(c),
            Err(e) => out += &format!("\\u{:04X}", e.unpaired_surrogate()),
        }
    }
    out + "\""
}
fn units() -> impl Strategy<Value = Vec<u16>> { prop::collection::vec(prop_oneof![4 => 0x20u16..0x7f, 1 => 0u16..0x20, 2 => 0xd800u16..0xdc00, 2 => 0xdc00u16..0xe000, 1 => any::<u16>(), 1 => Just(92)], 0..60) }

proptest! {
    #![proptest_config(ProptestConfig { cases: if std::env::var_os("PROPTEST_CASES").is_some() { ProptestConfig::default().cases } else { 2000 }, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn nichts_vom_proxy_bringt_uns_um(t in ".*", v in junk()) { let _ = (proto::read(&t), proto::read(&v.to_string())); }
    #[test]
    fn kein_text_bringt_uns_um(t in "\\PC*", b in prop::collection::vec(any::<u8>(), 0..300)) {
        let s = String::from_utf8_lossy(&b);
        for t in [&*t, &*s] { let _ = (read_link(t, None), clean_name(t), routes::safe_name(t), Proxy::parse(t), DeviceId::parse(t), routes::read_msg(&t.into())); }
        prop_assert!(clean_name(&t).chars().count() <= 40);
        prop_assert!(routes::safe_name(&t).len() <= 255 && routes::safe_name(&t.repeat(40)).len() <= 255);
        prop_assert_eq!(routes::safe_name(&routes::safe_name(&t)), routes::safe_name(&t));
    }
    #[test]
    fn link_im_text(before in "[ a-zäöü.,!\n]{0,40}", after in "[ .,!)>*\n][ a-zäöü.,!\n]{0,40}", n in 1usize..90, coded in any::<bool>()) {
        let link = str(&all("links")[usize::from(coded)]["text"]);
        // Umbrechen, wo es ein Mailprogramm täte
        let wrapped: String = link.chars().enumerate().flat_map(|(i, c)| (i > 0 && i % n == 0).then_some('\n').into_iter().chain([c])).collect();
        let got = read_link(&format!("{before} {wrapped}{after}"), None).map(|i| (i.invite, i.code));
        prop_assert_eq!(got, Ok(("000102030405060708090a0b0c0d0e0f".into(), if coded { "Werkstatt-7319!".into() } else { String::new() })));
    }
    #[test]
    fn unterschriften(b in prop::collection::vec(any::<u8>(), 0..90), m in any::<[u8; 8]>()) {
        let _ = raw_signature(&b);
        let _ = spki_of(&b.clone().into());
        let mut near = SoftKey::new(Duration::ZERO).sign(&m).unwrap();
        prop_assert!(raw_signature(&near).is_some());
        let at = usize::from(m[0]) % near.len();
        near[at] = m[1];
        let _ = raw_signature(&near);
    }
    #[test]
    fn halbe_zeichen(u in units(), all in any::<bool>()) {
        let mut line = js_json(&u, all).into_bytes();
        mend(&mut line);
        prop_assert_eq!(serde_json::from_slice::<String>(&line).unwrap(), String::from_utf16_lossy(&u));
        mend(&mut u.iter().map(|x| *x as u8).collect::<Vec<_>>());
    }
    /// Wo auch immer eine Werkbank den Text zerschneidet: Es kommt dasselbe an, und gezählt wird wie dort
    #[test]
    fn terminaltext(u in units(), cuts in prop::collection::vec(0usize..60, 0..8), all in any::<bool>()) {
        let (mut j, mut out, mut n, mut from) = (Joiner::default(), String::new(), 0, 0);
        let mut cuts: Vec<usize> = cuts.into_iter().map(|c| c.min(u.len())).chain([u.len()]).collect();
        cuts.sort();
        for c in cuts {
            let (t, k) = j.text(&js_json(&u[from..c], all));
            out += &t; n += k; from = c;
            prop_assert_eq!(n + j.open(), from as u64);
        }
        let mut want = String::from_utf16_lossy(&u);
        if j.open() > 0 { want.pop(); }
        prop_assert_eq!(out, want);
        let _ = (j.text("\"\\"), j.text("\\u12"), j.text(""), j.text("\"\\ud83d"), j.text("\"\\x\\\""));
    }
    #[test]
    fn kein_stand_bringt_uns_um(d in prop::collection::vec(junk(), 1..5)) {
        let (mut s, mut n) = (State::default(), 1.0);
        for d in &d {
            s = apply(&s, &mut n, &d.to_string());
            prop_assert!((0.0..=1.0).contains(&n));
            let _ = routes::read_msg(d);
            for m in ["history", "folders", "newSession", "terms", "search", "cwds", "renameMeeting"] {
                let r = routes::route(m).unwrap();
                if let Some(v) = routes::tag(r.result.as_ref().unwrap(), "abcdefghij", d.clone()) { let _ = routes::join(routes::Join::Newest, vec![v.clone(), v]); }
                if let Value::Array(a) = d { let _ = (routes::peers_in(r, a), routes::args_for(r, a, "abcdefghij")); }
            }
        }
        let _ = Mixer::default().mix(&[Part { whose: Whose { key: "abcdefghij".into(), id: String::new(), off: false, level: None }, state: Arc::new(s) }], &HashMap::new());
    }
}
proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// Wer den Link nicht kennt, kommt nie bis zu den Ziffern, egal was er schickt und wo er abreißt
    #[test]
    fn kopplung_mit_muell(junk in prop::collection::vec(any::<u8>(), 0..400), kind in 0u8..8, len in 0u16..600) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        let sent = [&[kind], &len.to_be_bytes()[..], &junk].concat();
        rt.block_on(async {
            for sent in [&sent, &junk] {
                let i = read_link(str(&all("links")[0]["text"]), None).unwrap();
                let (mut far, near) = tokio::io::duplex(4096);
                far.write_all(sent).await.unwrap();
                let r = run_joiner(near, dev(&WERTE["me"]), "Handy", &i, CancellationToken::new(), |_, _| panic!("Ziffern ohne Beweis"), oneshot::channel().1).await;
                assert!(r.is_err());
            }
        });
    }
}

/// Der Einladende reißt an jeder Stelle ab: Gespeichert wird nur nach dem eigenen Ja, und dann als ungewiss
#[tokio::test(start_paused = true)]
async fn abriss_an_jeder_stelle() {
    let i = read_link(str(&all("links")[0]["text"]), None).unwrap();
    let me = dev(&WERTE["me"]);
    let hello = [&proof(&i.secret, "einladung", &i.peer, &me)[..], &[9; 32], "Büro".as_bytes()].concat();
    let full = [&[2, 0, hello.len() as u8][..], &hello, &[5, 0, 0]].concat();
    let hello = full.len() - 3;
    for cut in 0..=full.len() {
        for yes in [true, false] {
            let (mut far, near) = tokio::io::duplex(4096);
            let (tell, answer) = oneshot::channel();
            let shown = Arc::new(std::sync::Mutex::new(None));
            let s = shown.clone();
            let i = i.clone();
            let run = tokio::spawn(async move { run_joiner(near, me, "Handy", &i, CancellationToken::new(), move |c, n| { *s.lock().unwrap() = Some((c, n)); let _ = tell.send(yes); }, answer).await });
            far.write_all(&full[..cut.min(hello)]).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            // SPEICHERN darf erst nach dem Ja kommen
            let mut got = vec![0; 4096];
            let n = far.read(&mut got).await.unwrap();
            got.truncate(n);
            if cut > hello { let _ = far.write_all(&full[hello..cut]).await; tokio::time::sleep(Duration::from_millis(50)).await; }
            let _ = far.shutdown().await;
            drop(far);
            let r = run.await.unwrap();
            assert_eq!(shown.lock().unwrap().is_some(), cut >= hello, "{cut}");
            match (cut >= hello, yes) {
                (false, _) => assert_eq!(r, Err(PairError::Gone), "{cut}"),
                (true, false) => assert_eq!(r, Err(PairError::CodeMismatch), "{cut}"),
                (true, true) => assert_eq!(r, Ok(Paired { name: "Büro".into(), pending: cut < full.len() }), "{cut}"),
            }
        }
    }
}
/// Jeder Grund einer Absage kommt an, und ein vertauschter Beweis fällt auf
#[tokio::test(start_paused = true)]
async fn absagen() {
    let i = read_link(str(&all("links")[0]["text"]), None).unwrap();
    let me = dev(&WERTE["me"]);
    let run = async |sent: Vec<u8>, cancel: Option<Duration>| {
        let (mut far, near) = tokio::io::duplex(4096);
        far.write_all(&sent).await.unwrap();
        let c = CancellationToken::new();
        if let Some(d) = cancel { let c = c.clone(); tokio::spawn(async move { tokio::time::sleep(d).await; c.cancel(); }); }
        let (_tell, answer) = oneshot::channel();
        let r = run_joiner(near, me, "Handy", &i, c, |_, _| {}, answer).await;
        let mut said = Vec::new();
        far.read_to_end(&mut said).await.unwrap();
        (r.unwrap_err(), said)
    };
    let why = [PairError::Declined, PairError::Expired, PairError::Spent, PairError::BadProof, PairError::CodeMismatch, PairError::Time, PairError::Protocol, PairError::Own];
    for (n, w) in why.into_iter().enumerate() { assert_eq!(run(vec![7, 0, 1, n as u8], None).await.0, w); }
    assert_eq!((run(vec![7, 0, 0], None).await.0, run(vec![7, 0, 1, 99], None).await.0), (PairError::Declined, PairError::Declined));
    let hello = |role: &str| { let b = [&proof(&i.secret, role, &i.peer, &me)[..], &[9; 32], b"B"].concat(); [&[2, 0, b.len() as u8][..], &b].concat() };
    let last = |said: &[u8]| said[said.len() - 4..].to_vec();
    let (e, said) = run(hello("beitritt"), None).await;
    assert_eq!((e, last(&said)), (PairError::BadProof, vec![7, 0, 1, 3]), "vertauschte Rolle");
    let (e, said) = run(vec![], None).await;
    assert_eq!((e, last(&said)), (PairError::Time, vec![7, 0, 1, 5]));
    let (e, said) = run(vec![2, 255, 255], None).await;
    assert_eq!((e, last(&said)), (PairError::Protocol, vec![7, 0, 1, 6]), "übergroß");
    let (e, said) = run([hello("einladung"), vec![5, 0, 0]].concat(), None).await;
    assert_eq!((e, last(&said)), (PairError::Protocol, vec![7, 0, 1, 6]), "SPEICHERN vor dem Ja");
    let (e, said) = run(hello("einladung"), Some(Duration::from_secs(9))).await;
    assert_eq!((e, last(&said)), (PairError::Cancelled, vec![7, 0, 1, 0]), "Abbrechen sagt es der anderen Seite");
    assert_eq!(run(hello("einladung"), None).await.0, PairError::Time, "fünf Minuten für beide Menschen");
}

/// 64 MB Text sind erlaubt, Millionen winziger Werte darin nicht
#[test]
fn zu_viele_winzige_werte() {
    use crate::{client::MAX_STAND, wire::{MAX_VALUE, read, weight}};
    for one in ["0,", "{},", "[],", "{\"a\":0},", "\"\","] { let t = format!("[{}0]", one.repeat(4_000_000)); assert!(weight(t.as_bytes()) > MAX_STAND && read(t.as_bytes(), MAX_VALUE).is_none(), "{one}"); }
    // Ein Text ist ein Wert, gleich was darin steht
    let text = serde_json::to_string(&json!({ "v": "a,b,[\"{\\,".repeat(3_000_000) })).unwrap();
    assert!(weight(text.as_bytes()) < 1000 && read(text.as_bytes(), MAX_VALUE).is_some());
    for x in [&b""[..], b"\"", b"\"\\", b"\\\",", b"[0,1]"] { assert!(weight(x) < 1000); }
}
/// Jede Liste so lang wie erlaubt, jeder Eintrag so voll wie im Alltag: Das muss durchgehen, mit viel Abstand
#[test]
fn der_groesste_echte_stand_geht_durch() {
    use crate::{client::MAX_STAND, state::{MAX_ENTRY, State, apply}, wire::weight};
    let list = |n: usize, f: &dyn Fn(usize) -> Value| json!({ "set": (0..n).map(f).collect::<Vec<_>>() });
    let shot = |i: usize| json!({ "id": format!("s{i}"), "file": format!("bild-{i}.png"), "annotated": "", "t": i, "description": "Was darauf zu sehen ist" });
    let x = json!({
        "projects": list(3000, &|i| json!({ "id": format!("p{i}"), "name": "Projekt", "root": "C:\\Projects\\projekt", "dirs": ["C:\\Projects\\projekt", "D:\\daten"], "hue": 3, "mark": "PR", "pinned": false, "hidden": false, "lastActivity": 1.7e12 })),
        "sessions": list(6000, &|i| json!({ "id": format!("s{i}"), "projectId": "p1", "cwd": "C:\\Projects\\projekt", "title": "Eine Sitzung mit einem Titel", "icon": "🔧", "lastPrompt": "mach das bitte fertig, ".repeat(20), "lastActivity": 1.7e12, "createdAt": 1.7e12, "ptyId": "t1", "keep": false, "live": { "status": "busy", "place": "hier" } })),
        "assets": list(20_000, &|i| json!({ "id": format!("a{i}"), "projectId": "p1", "sessionId": "s1", "name": "datei.txt", "path": "C:\\Projects\\projekt\\src\\ordner\\datei.txt", "kind": "text", "by": "claude", "at": 1.7e12, "size": 1234 })),
        "links": list(20_000, &|i| json!({ "id": format!("l{i}"), "projectId": "p1", "sessionId": "s1", "url": "https://example.com/seite/mit/pfad", "title": "Eine Seite", "at": 1.7e12, "by": "claude", "pinned": false })),
        "contacts": list(3000, &|i| json!({ "id": format!("k{i}"), "projectId": "p1", "name": "Vorname Nachname", "role": "Rolle", "company": "Firma", "email": "a@example.com", "phone": "1", "note": "" })),
        "meetings": list(500, &|i| json!({ "id": format!("m{i}"), "projectId": "p1", "name": "Besprechung", "dir": "C:\\Meetings", "at": 1.7e12, "durationS": 3600, "audio": [{ "kind": "mic", "file": "a.mp3", "offsetS": 0 }, { "kind": "system", "file": "b.mp3", "offsetS": 0 }], "videos": [], "shots": (0..20).map(shot).collect::<Vec<_>>(), "attention": [], "transcript": "t.md", "linked": true })),
    }).to_string();
    let heavy = weight(x.as_bytes());
    println!("voller Stand: {:.1} MB, Gewicht {} von {} Millionen", x.len() as f64 / 1e6, heavy / 1_000_000, MAX_STAND / 1_000_000);
    assert!(heavy < MAX_STAND * 7 / 10);
    let s = apply(&State::default(), &mut 1.0, &x);
    assert_eq!((s.projects.len(), s.sessions.len(), s.assets.len(), s.links.len(), s.contacts.len(), s.meetings.len()), (3000, 6000, 20_000, 20_000, 3000, 500));
    // Der größte einzelne Eintrag
    let big = json!({ "id": "m", "projectId": "p", "name": "n", "shots": (0..5000).map(shot).collect::<Vec<_>>(), "attention": (0..2000).map(|i| json!({ "start": i, "end": i + 1 })).collect::<Vec<_>>() }).to_string();
    assert!(weight(big.as_bytes()) < MAX_ENTRY / 2, "{}", weight(big.as_bytes()));
}
