//! Verbrauch: Limits der Claude-Konten und Tokens, zusammengezählt über alle PCs. Rechnet wie `UsagePane.tsx` am Desktop, damit beide dasselbe zeigen.
//! Siehe werkbank/docs/VERBRAUCH.md. Die Grenzen der Abschnitte gibt die App vor: Nur sie kennt Zeitzone und Wochenanfang.
use crate::{engine::Engine, say::*, types::*, view::limit_kind};
use futures_util::future::join_all;
use leitung::{self as l, PeerInfo, PeerStatus, State};
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, time::Duration};

/// So lange darf ein PC zählen. Danach fehlt er in der Summe, und das steht dabei
const PATIENCE: Duration = Duration::from_secs(20);
pub const MAX_EDGES: usize = 400;
/// Anfang 2024. Claude Code gibt es seit 2025: Was älter sein will, kommt von einer falschen Uhr oder einem falschen PC
const EARLIEST: i64 = 1_704_067_200_000;

/// Das Konto, das seinem Limit am nächsten ist, steht vorne. Abgelaufenes kommt nicht mehr vor
pub fn accounts(s: &State, peers: &[PeerInfo], now: i64) -> Vec<ClaudeAccount> {
    let mut out: Vec<ClaudeAccount> = s
        .accounts
        .iter()
        .map(|a| {
            let limits: Vec<UsageLimit> = a
                .current(now)
                .map(|l| UsageLimit { kind: limit_kind(l.kind), used: l.used, resets: l.resets, at: l.at })
                .collect();
            ClaudeAccount {
                id: a.id.clone(),
                name: a.name.clone(),
                plan: a.plan.clone(),
                used: limits.iter().map(|l| l.used).fold(0.0, f64::max),
                limits,
                pcs: a.on.iter().filter_map(|id| peers.iter().find(|p| p.id == *id)).map(|p| p.name.clone()).collect(),
            }
        })
        .filter(|a| !a.limits.is_empty())
        .collect();
    out.sort_by(|a, b| b.used.total_cmp(&a.used));
    out
}

#[derive(Deserialize)]
struct WShare {
    #[serde(default)]
    id: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "projectId")]
    project_id: String,
    sum: Vec<f64>,
}
#[derive(Deserialize)]
struct WUsage {
    since: f64,
    ready: f64,
    bars: Vec<Vec<f64>>,
    projects: Vec<WShare>,
    sessions: Vec<WShare>,
    models: Vec<WShare>,
}
fn tokens(x: &[f64]) -> Tokens {
    let n = |i: usize| x.get(i).copied().unwrap_or_default() as i64;
    Tokens { output: n(0), agents: n(1), input: n(2), cache_read: n(3), cache_write: n(4) }
}
impl std::ops::AddAssign for Tokens {
    fn add_assign(&mut self, b: Self) {
        for (x, y) in [(&mut self.output, b.output), (&mut self.agents, b.agents), (&mut self.input, b.input), (&mut self.cache_read, b.cache_read), (&mut self.cache_write, b.cache_write)] {
            *x = x.saturating_add(y);
        }
    }
}
/// claude-opus-5-6-20260101 → Opus 5.6. Was anders heißt, bleibt, wie es ist
pub fn model_name(id: &str) -> String {
    let (base, extra) = id.split_once('[').map_or((id, None), |(a, b)| (a, Some(b)));
    let parts: Vec<&str> = base.split('-').collect();
    let digits = |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let ["claude", family, major, rest @ ..] = &parts[..] else { return id.into() };
    if family.is_empty() || !family.bytes().all(|b| b.is_ascii_lowercase()) || !digits(major, 9) {
        return id.into();
    }
    let dated = |s: &str| s.len() == 8 && digits(s, 8);
    let minor = match rest {
        [] => None,
        [d] if dated(d) => None,
        [m] if digits(m, 2) => Some(m),
        [m, d] if digits(m, 2) && dated(d) => Some(m),
        _ => return id.into(),
    };
    let mut out = format!("{}{} {major}", family[..1].to_uppercase(), &family[1..]);
    if let Some(m) = minor {
        out += &format!(".{m}");
    }
    if let Some(x) = extra {
        out += &format!(" [{x}");
    }
    out
}

/// Gleiche Einträge verschiedener PCs werden einer: Modelle und „Ohne Projekt“
#[derive(Default)]
struct Pile(HashMap<String, UsageShare>);
impl Pile {
    fn add(&mut self, x: WShare) {
        let model = !x.model.is_empty();
        let id = if model { x.model } else { x.id };
        let name = if model { model_name(&id) } else if x.title.is_empty() { x.name } else { x.title };
        let entry = self.0.entry(id.clone()).or_insert(UsageShare { id, name, project_id: x.project_id, sum: Tokens::default() });
        entry.sum += tokens(&x.sum);
    }
    fn sorted(self) -> Vec<UsageShare> {
        let mut all: Vec<UsageShare> = self.0.into_values().collect();
        all.sort_by(|a, b| (b.sum.output, b.sum.cache_read).cmp(&(a.sum.output, a.sum.cache_read)).then_with(|| a.id.cmp(&b.id)));
        all
    }
}

/// peer: ganze Kennung eines PCs, sonst alle zusammen. Wer fehlt oder nur einen Teil zählt, steht in `notes`
pub async fn usage(engine: &dyn Engine, peer: Option<&str>, edges: &[i64]) -> Result<Usage, Fail> {
    if !(2..=MAX_EDGES).contains(&edges.len()) || !edges.is_sorted() {
        return Err(fail("remote.errFailed"));
    }
    let peers = engine.peers();
    // Wer nichts zeigt, kommt gar nicht vor
    let chosen: Vec<&PeerInfo> =
        peers.iter().filter(|p| peer.is_none_or(|id| p.id == id) && p.status != PeerStatus::Removed && p.granted.is_none_or(|g| g.projects != l::Shared::None)).collect();
    let answers = join_all(chosen.iter().map(|p| async move {
        let miss = |key: &str| Err(say_with(key, &[("name", &p.name)]));
        // Eine verbundene Werkbank, die nichts über ihre Limits sagt, kennt auch diese Frage noch nicht
        match (p.status, p.granted) {
            (PeerStatus::Versions, _) => return miss("usage.missUpdate"),
            (PeerStatus::Connected, Some(g)) if g.limits.is_none() => return miss("usage.missUpdate"),
            (PeerStatus::Connected, _) => {}
            _ => return miss("usage.missOffline"),
        }
        let answer = tokio::time::timeout(PATIENCE, engine.call("usage", json!([p.id, edges]))).await;
        match answer.ok().and_then(Result::ok).and_then(|v| serde_json::from_value::<WUsage>(v).ok()) {
            Some(u) if u.bars.len() == edges.len() - 1 => Ok(u),
            _ => miss("usage.missFailed"),
        }
    }))
    .await;

    let mut out = Usage { since: 0, ready: 1.0, bars: vec![Tokens::default(); edges.len() - 1], sum: Tokens::default(), projects: vec![], sessions: vec![], models: vec![], notes: vec![] };
    let now = crate::rt::now();
    let (mut projects, mut sessions, mut models) = (Pile::default(), Pile::default(), Pile::default());
    for (p, a) in chosen.iter().zip(answers) {
        let u = match a {
            Ok(u) => u,
            Err(why) => {
                out.notes.push(why);
                continue;
            }
        };
        if p.granted.is_some_and(|g| g.projects == l::Shared::Some) {
            out.notes.push(say_with("usage.partly", &[("name", &p.name)]));
        }
        out.ready = out.ready.min(u.ready);
        let since = (u.since as i64).max(EARLIEST);
        if u.since > 0.0 && since <= now && (out.since == 0 || since < out.since) {
            out.since = since;
        }
        for (sum, x) in out.bars.iter_mut().zip(&u.bars) {
            *sum += tokens(x);
            out.sum += tokens(x);
        }
        u.projects.into_iter().for_each(|x| projects.add(x));
        u.sessions.into_iter().for_each(|x| sessions.add(x));
        u.models.into_iter().for_each(|x| models.add(x));
    }
    (out.projects, out.sessions, out.models) = (projects.sorted(), sessions.sorted(), models.sorted());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modellnamen() {
        for (id, name) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-opus-5-6-20260101", "Opus 5.6"),
            ("claude-opus-5", "Opus 5"),
            ("claude-sonnet-5-20260101", "Sonnet 5"),
            ("claude-opus-5-6[1m]", "Opus 5.6 [1m]"),
            ("claude-3-5-sonnet-20241022", "claude-3-5-sonnet-20241022"),
            ("claude-ö-5", "claude-ö-5"),
            ("claude--5", "claude--5"),
            ("claude-opus-", "claude-opus-"),
            ("gpt-5", "gpt-5"),
            ("", ""),
        ] {
            assert_eq!(model_name(id), name, "{id}");
        }
    }
    /// Die Beispieldaten zeigen jeden Hinweis einmal, und auch dort gehen die Summen auf
    #[tokio::test]
    async fn beispieldaten() {
        struct Quiet;
        impl l::Events for Quiet {
            fn changed(&self) {}
            fn message(&self, _: l::MessageKind, _: l::Msg) {}
        }
        for en in [false, true] {
            let demo = crate::demo::Demo::new(en, "", std::sync::Arc::new(Quiet));
            let (now, day) = (crate::rt::now(), 86_400_000);
            let edges: Vec<i64> = (0..=30).map(|i| now - (30 - i) * day).collect();
            let u = usage(&*demo, None, &edges).await.unwrap();
            let sum = |l: &[UsageShare]| l.iter().map(|x| x.sum.output).sum::<i64>();
            assert!(u.sum.output > 10_000_000 && (sum(&u.projects) - u.sum.output).abs() < 100 && (sum(&u.models) - u.sum.output).abs() < 100, "{:?}", u.sum);
            assert_eq!(u.notes.iter().map(|n| &*n.key).collect::<Vec<_>>(), ["usage.missOffline", "usage.partly"]);
            assert!(u.projects.is_sorted_by(|a, b| a.sum.output >= b.sum.output) && u.projects.iter().all(|p| !p.name.is_empty()));
            let one = usage(&*demo, Some(&demo.peers()[1].id), &edges).await.unwrap();
            assert!(one.sum.output > 0 && one.sum.output < u.sum.output && one.notes.is_empty());
            let a = accounts(&demo.state(), &demo.peers(), now);
            assert_eq!(a.iter().map(|a| (a.used, a.pcs.len(), a.limits.len())).collect::<Vec<_>>(), [(86.0, 1, 2), (61.0, 2, 2)]);
        }
    }
    #[test]
    fn zusammenzaehlen() {
        let mut p = Pile::default();
        let x = |id: &str, model: &str, n: f64| WShare { id: id.into(), model: model.into(), name: String::new(), title: String::new(), project_id: String::new(), sum: vec![n, 1.0] };
        for s in [x("", "", 5.0), x("", "", 7.0), x("@a~p", "", 9.0)] {
            p.add(s);
        }
        let all = p.sorted();
        assert_eq!(all.iter().map(|x| (&*x.id, x.sum.output, x.sum.agents, x.sum.input)).collect::<Vec<_>>(), [("", 12, 2, 0), ("@a~p", 9, 1, 0)]);
        let mut t = tokens(&[1e300]);
        t += tokens(&[1e300]);
        assert_eq!(t.output, i64::MAX);
    }
}
