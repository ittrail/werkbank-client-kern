//! Suche nach Titeln, gleiche Regeln wie werkbank/src/shared/fuzzy.ts

/// Klein, ohne Akzente, ß als ss. Deckt ab, was in europäischen Namen vorkommt; alles andere bleibt, wie es ist
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => 'i',
            'ľ' | 'ļ' | 'ĺ' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò'..='ö' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
            'ť' | 'ţ' | 'ț' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'ß' => {
                out.push('s');
                's'
            }
            '\u{300}'..='\u{36f}' => continue,
            c => c,
        };
        out.push(plain);
    }
    out
}
/// Vorbereitete Suchworte: Beim Tippen laufen sie über Tausende Titel
pub struct Query(Vec<String>);
impl Query {
    pub fn new(q: &str) -> Self {
        Query(fold(q).split_whitespace().map(String::from).collect())
    }
    /// 0 = kein Treffer, bis etwa 1. Jedes Wort muss vorkommen, notfalls als Anfangsbuchstaben
    pub fn score(&self, text: &str) -> f64 {
        if self.0.is_empty() {
            return 0.0;
        }
        let t = fold(text);
        let mut sum = 0.0;
        for w in &self.0 {
            let Some(at) = t.find(w.as_str()) else {
                let first: String = t.split(|c: char| !c.is_alphanumeric()).filter_map(|p| p.chars().next()).collect();
                if w.chars().count() > 1 && first.contains(w.as_str()) {
                    sum += 0.55;
                    continue;
                }
                return 0.0;
            };
            let start = t[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            let end = t[at + w.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            let place = t[..at].encode_utf16().count() as f64 / 600.0;
            sum += (if start && end { 1.0 } else if start { 0.85 } else { 0.5 }) - place.min(0.1);
        }
        sum / self.0.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Erwartungen aus werkbank/src/shared/fuzzy.ts nachgerechnet
    #[test]
    fn scores_like_the_desktop() {
        let s = |q: &str, t: &str| (Query::new(q).score(t) * 1000.0).round() / 1000.0;
        assert_eq!(s("post", "Postkorb"), 0.85);
        assert_eq!(s("postkorb", "Postkorb"), 1.0);
        assert_eq!(s("korb", "Postkorb"), 0.493);
        assert_eq!(s("pla", "Physio Pläne"), 0.838);
        assert_eq!(s("klp", "Klickprototyp"), 0.0);
        assert_eq!(s("ks", "kesa Showcase"), 0.55);
        assert_eq!(s("masse", "Maße"), 1.0);
        assert_eq!(s("  ", "x"), 0.0);
        assert_eq!(s("a b", "a"), 0.0);
    }
}
