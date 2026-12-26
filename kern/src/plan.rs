//! Zeitpläne: was an einer Eingabe nicht stimmt und wie sie zum PC reist. Gegenstück zu werkbank/src/shared/plan.ts, siehe werkbank/docs/ZEITPLAN.md.
use crate::{say::*, types::*};
use serde_json::{Value, json};

const MAX_PROMPT: usize = 1_000_000;
const MAX_TITLE: usize = 100;
const DAY: i64 = 86_400_000;

fn clock(s: &str) -> Option<(i64, i64)> {
    let (h, m) = s.split_once(':').filter(|(h, m)| h.len() == 2 && m.len() == 2 && s.bytes().filter(u8::is_ascii_digit).count() == 4)?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}
/// Tage seit dem 1. 1. 1970; None = Diesen Tag gibt es nicht
fn date(s: &str) -> Option<i64> {
    let digits = s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    let (y, m, d): (i64, i64, i64) = digits.then(|| Some((s[..4].parse().ok()?, s[5..7].parse().ok()?, s[8..].parse().ok()?)))??;
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let most = match m {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    // Das Jahr beginnt hier im März, dann steht der Schalttag am Ende
    let (y, n) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    ((1..=12).contains(&m) && (1..=most).contains(&d)).then(|| 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * n + 2) / 5 + d - 1 - 719_468)
}
fn days(p: &PlanInput) -> Vec<i32> {
    let mut out: Vec<i32> = p.days.iter().copied().filter(|d| (1..=7).contains(d)).collect();
    out.sort_unstable();
    out.dedup();
    out
}
/// Wie `planProblem`, ohne „schon vorbei“: Wie spät es auf dem PC ist, weiß nur er
pub fn problem(p: &PlanInput) -> Option<Phrase> {
    let key = if p.prompt.trim().is_empty() {
        "plan.noPrompt"
    } else if p.prompt.len() > MAX_PROMPT && p.prompt.encode_utf16().count() > MAX_PROMPT {
        "plan.tooLong"
    } else if clock(&p.time).is_none() {
        "plan.noTime"
    } else if p.repeat == Repeat::Weekly && days(p).is_empty() {
        "plan.noDays"
    } else if p.repeat == Repeat::Once && date(&p.date).is_none() {
        "plan.noDate"
    } else {
        return None;
    };
    Some(say(key))
}
/// Die Argumente für `savePlan`. Tage und Datum reisen nur mit, wo sie gelten
pub fn args(p: PlanInput) -> Value {
    let (title, days) = (cut(p.title.trim(), MAX_TITLE), days(&p));
    let repeat = match p.repeat {
        Repeat::Once => "einmal",
        Repeat::Daily => "taeglich",
        Repeat::Workdays => "werktags",
        Repeat::Weekly => "woechentlich",
    };
    let mut out = json!({ "projectId": p.project_id, "title": title, "prompt": p.prompt, "time": p.time, "repeat": repeat, "on": p.on });
    if let Some(id) = p.id.filter(|x| !x.is_empty()) {
        out["id"] = id.into();
    }
    match p.repeat {
        Repeat::Weekly => out["days"] = days.into(),
        Repeat::Once => out["date"] = p.date.into(),
        _ => {}
    }
    json!([out])
}

/// Wie `nextRun`, 0 = keiner mehr. offset: wie viele ms die Ortszeit zu diesem Zeitpunkt vorgeht. Nur für die Demo: Von einem echten PC kommt der Zeitpunkt fertig, dort kann es eine andere Ortszeit sein
pub fn next_run(p: &leitung::Plan, after: i64, offset: impl Fn(i64) -> i64) -> i64 {
    use leitung::Repeat;
    let Some((h, m)) = clock(&p.time) else { return 0 };
    // Die Stunde, die im Frühjahr fehlt, rückt eine weiter, und die im Herbst doppelte gilt beim ersten Mal
    let at = |day: i64| {
        let wall = day * DAY + (h * 60 + m) * 60_000;
        let (early, late) = (wall - offset(wall - DAY), wall - offset(wall + DAY));
        if early + offset(early) != wall && late + offset(late) == wall { late } else { early }
    };
    if p.repeat == Repeat::Once {
        return date(&p.date).map(at).filter(|t| *t > after).unwrap_or_default();
    }
    let today = (after + offset(after)).div_euclid(DAY);
    // Der 1. 1. 1970 war ein Donnerstag
    let fits = |day: i64| {
        let n = (day + 3).rem_euclid(7) as u8 + 1;
        p.repeat == Repeat::Daily || if p.repeat == Repeat::Workdays { n < 6 } else { p.days.contains(&n) }
    };
    (today..today + 9).filter(|d| fits(*d)).map(at).find(|t| *t > after).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOUR: i64 = 3_600_000;
    fn input() -> PlanInput {
        PlanInput { id: None, project_id: "@aaaaaaaaaa~p".into(), title: String::new(), prompt: "x".into(), time: "07:30".into(), repeat: Repeat::Daily, days: vec![], date: String::new(), on: true }
    }
    #[test]
    fn eingaben() {
        let wrong = |p: PlanInput| problem(&p).map(|p| p.key).unwrap_or_default();
        assert_eq!(wrong(input()), "");
        assert_eq!(wrong(PlanInput { prompt: " \n".into(), time: "x".into(), ..input() }), "plan.noPrompt");
        assert_eq!(wrong(PlanInput { prompt: "ä".repeat(MAX_PROMPT), ..input() }), "", "gezählt werden Zeichen, nicht Bytes");
        assert_eq!(wrong(PlanInput { prompt: "🙂".repeat(MAX_PROMPT / 2 + 1), ..input() }), "plan.tooLong");
        for t in ["", "7:30", "24:00", "12:60", "-1:30", "+7:30", "12:3٣", "07:30 "] {
            assert_eq!(wrong(PlanInput { time: t.into(), ..input() }), "plan.noTime", "{t}");
        }
        assert_eq!(wrong(PlanInput { repeat: Repeat::Weekly, days: vec![0, 8], ..input() }), "plan.noDays");
        assert_eq!(wrong(PlanInput { repeat: Repeat::Weekly, days: vec![7], ..input() }), "");
        for (d, ok) in [("2026-02-28", true), ("2028-02-29", true), ("2026-02-29", false), ("2100-02-29", false), ("2026-13-01", false), ("2026-00-10", false), ("2026-04-31", false), ("2026-1-01", false), ("", false), ("24.12.2026", false), ("2026-12-2ä", false)] {
            assert_eq!(wrong(PlanInput { repeat: Repeat::Once, date: d.into(), ..input() }), if ok { "" } else { "plan.noDate" }, "{d}");
        }
        assert_eq!((date("1970-01-01"), date("2000-03-01"), date("2026-12-25")), (Some(0), Some(11_017), Some(20_812)));
    }
    #[test]
    fn auf_die_leitung() {
        let p = PlanInput { title: format!("  {} ", "ä".repeat(120)), days: vec![5, 9, 1, 5], date: "2026-12-24".into(), ..input() };
        assert_eq!(args(p.clone()), json!([{ "projectId": "@aaaaaaaaaa~p", "title": "ä".repeat(100), "prompt": "x", "time": "07:30", "repeat": "taeglich", "on": true }]));
        let weekly = args(PlanInput { id: Some("@aaaaaaaaaa~z".into()), repeat: Repeat::Weekly, ..p.clone() });
        assert_eq!((&weekly[0]["id"], &weekly[0]["days"], weekly[0].get("date")), (&json!("@aaaaaaaaaa~z"), &json!([1, 5]), None));
        let once = args(PlanInput { id: Some(String::new()), repeat: Repeat::Once, ..p });
        assert_eq!((once[0].get("id"), once[0].get("days"), &once[0]["date"]), (None, None, &json!("2026-12-24")));
    }
    /// Erwartungen aus `nextRun` am Desktop, TZ=Europe/Vienna
    #[test]
    fn naechster_lauf() {
        // Sommerzeit 2026: ab 29. März und bis 25. Oktober, jeweils 01:00 UTC
        let vienna = |t: i64| if (1_774_746_000_000..1_792_890_000_000).contains(&t) { 2 * HOUR } else { HOUR };
        let plan = |time: &str, repeat, days: &[u8], date: &str| leitung::Plan { id: "z".into(), project_id: "p".into(), title: String::new(), prompt: "x".into(), time: time.into(), repeat, days: days.to_vec(), date: date.into(), on: true, next: 0, runs: vec![] };
        use leitung::Repeat::*;
        for (time, repeat, days, date, after, want) in NEXT {
            let repeat = [Once, Daily, Workdays, Weekly][*repeat];
            assert_eq!(next_run(&plan(time, repeat, days, date), *after, vienna), *want, "{time} {repeat:?} {days:?} {date} nach {after}");
        }
    }
    /// Uhrzeit, Wiederholung, Tage, Datum, nach, erwartet
    type Case = (&'static str, usize, &'static [u8], &'static str, i64, i64);
    /// Vom Desktop ausgerechnet: `nextRun` in werkbank/src/shared/plan.ts mit TZ=Europe/Vienna
    const NEXT: &[Case] = &[
        ("06:30", 2, &[], "", 1798196400000, 1798435800000),
        ("06:30", 2, &[], "", 1798110000000, 1798176600000),
        ("16:00", 1, &[], "", 1798210800000, 1798297200000),
        ("16:00", 1, &[], "", 1798210740000, 1798210800000),
        ("07:00", 3, &[1, 4], "", 1798196400000, 1798437600000),
        ("07:00", 3, &[5], "", 1798196400000, 1798783200000),
        ("00:00", 3, &[7], "", 1798325940000, 1798326000000),
        ("23:59", 1, &[], "", 1798757970000, 1798844340000),
        ("02:30", 1, &[], "", 1774699200000, 1774747800000),
        ("02:30", 1, &[], "", 1774747800000, 1774830600000),
        ("03:30", 1, &[], "", 1774699200000, 1774747800000),
        ("01:59", 1, &[], "", 1774699200000, 1774745940000),
        ("02:30", 1, &[], "", 1792843200000, 1792888200000),
        ("02:30", 1, &[], "", 1792888200000, 1792978200000),
        ("03:00", 1, &[], "", 1792843200000, 1792893600000),
        ("12:00", 1, &[], "", 1792843200000, 1792926000000),
        ("09:00", 0, &[], "2026-07-01", 1782777600000, 1782889200000),
        ("09:00", 0, &[], "2026-07-01", 1782889200000, 0),
        ("02:30", 0, &[], "2026-03-29", 1772323200000, 1774747800000),
        ("02:30", 0, &[], "2026-10-25", 1772323200000, 1792888200000),
        ("07:00", 3, &[], "", 1798196400000, 0),
    ];
}
