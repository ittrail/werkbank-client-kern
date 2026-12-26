//! Suche in Claudes Antworten: was die Apps davon zeigen. Gesucht wird auf den PCs, siehe werkbank/docs/SUCHE.md.

/// Unter zwei Zeichen fände jede Antwort etwas
pub const LEAST: usize = 2;
/// Mehr nimmt kein PC an
const MOST: usize = 1000;

/// Was von der Frage hinausgeht. None = noch zu kurz
pub fn query(q: &str) -> Option<String> {
    let q = q.trim();
    (q.chars().count() >= LEAST).then(|| crate::say::cut(q, MOST))
}

/// Ein Ausschnitt ohne die Zeichen, mit denen Claude fett, Code und Tabellen schreibt. Wie `bareText` in werkbank/src/renderer/Palette.tsx
pub fn bare(s: &str) -> String {
    let c = without_rules(&s.chars().collect::<Vec<_>>());
    let space = |i: usize| c.get(i).is_some_and(|c| c.is_whitespace());
    let run = |i: usize, what: char| c[i.min(c.len())..].iter().take_while(|c| **c == what).count();
    let (mut out, mut i) = (String::with_capacity(s.len()), 0);
    while i < c.len() {
        // Überschriften nur am Anfang eines Worts: „C#“ und „#12“ bleiben
        let hash = if space(i) { i + 1 } else { i };
        let marks = if space(i) || i == 0 { run(hash, '#') } else { 0 };
        let skip = if run(i, '*') >= 2 {
            2
        } else if c[i] == '`' {
            run(i, '`')
        } else if space(i) && run(i + 1, '|') > 0 && (space(i + 2) || i + 2 == c.len()) {
            2
        } else if (1..=6).contains(&marks) && space(hash + marks) {
            hash + marks - i
        } else {
            out.push(c[i]);
            i += 1;
            continue;
        };
        // Fett und Code stehen im Satz: Ein Leerzeichen dafür stünde vor dem Punkt
        if !matches!(c[i], '*' | '`') {
            out.push(' ');
        }
        i += skip;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Ohne die Zeile |---|:-:| zwischen Kopf und Inhalt einer Tabelle
fn without_rules(c: &[char]) -> Vec<char> {
    /// Ende einer Zelle aus Strichen samt dem | dahinter
    fn cell(c: &[char], mut i: usize) -> Option<usize> {
        let skip = |mut i: usize, f: &dyn Fn(char) -> bool, most: usize| {
            let from = i;
            while i - from < most && c.get(i).is_some_and(|x| f(*x)) {
                i += 1;
            }
            i
        };
        i = skip(i, &char::is_whitespace, usize::MAX);
        i = skip(i, &|x| x == ':', 1);
        let dashes = skip(i, &|x| x == '-', usize::MAX);
        if dashes == i {
            return None;
        }
        i = skip(dashes, &|x| x == ':', 1);
        i = skip(i, &char::is_whitespace, usize::MAX);
        (c.get(i) == Some(&'|')).then_some(i + 1)
    }
    let (mut out, mut i) = (Vec::with_capacity(c.len()), 0);
    while i < c.len() {
        let mut end = i + 1;
        if c[i] == '|' {
            while let Some(n) = cell(c, end) {
                end = n;
            }
        }
        out.push(if end > i + 1 { ' ' } else { c[i] });
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Erwartungen aus `bareText` am Desktop
    #[test]
    fn ohne_zeichen() {
        for (from, to) in [
            ("**Fertig:** `npm run dev` läuft", "Fertig: npm run dev läuft"),
            ("aus `alarm_log`. Bei **63**, dann", "aus alarm_log. Bei 63, dann"),
            ("… | Stütze | Wind | |---|:-:| | 4 | 62 | …", "… Stütze Wind 4 62 …"),
            ("## Ergebnis C# und #12 ### Offen", "Ergebnis C# und #12 Offen"),
            ("```ts const a = b || c ```", "ts const a = b || c"),
            ("a|b | c |", "a|b c"),
            ("|---|", ""),
            ("| --", "| --"),
            ("####### sieben", "####### sieben"),
            ("2 * 3 *kursiv* ***", "2 * 3 *kursiv* *"),
            ("🙂 **ä** ", "🙂 ä"),
            ("", ""),
        ] {
            assert_eq!(bare(from), to, "{from}");
        }
    }
    #[test]
    fn fragen() {
        assert_eq!((query(" a "), query(" ab "), query("ö🙂")), (None, Some("ab".into()), Some("ö🙂".into())));
        assert_eq!(query(&"🙂".repeat(900)).unwrap().encode_utf16().count(), 1000);
    }
}
