//! Getipptes, das nicht ankam. Es kann ein Passwort sein: Der Text bleibt im Kern, bis die App ausdrücklich nach ihm fragt, und darum ist das hier
//! kein Eintrag wie die anderen, den Kotlin und Swift mit allen Feldern ausschreiben, sobald ihn jemand protokolliert.
use crate::{
    client::Core,
    rt::{now, rt},
    term::{PASTED, enter, lock, prompt},
    types::Phrase,
};
use std::sync::{Arc, Mutex, Weak};

/// Eingaben an ein Terminal, die nicht hinausgingen oder von denen niemand weiß, ob sie ankamen. Was kurz hintereinander kam, steht zusammen in einer.
/// Von selbst wiederholt der Kern nichts: Es könnte schon angekommen sein, oder der Mensch will es nicht mehr
#[derive(uniffi::Object)]
pub struct Unsent {
    id: String,
    why: Phrase,
    maybe: bool,
    chars: u64,
    text: String,
    /// Leer, sobald es noch einmal unterwegs ist oder nie wieder sein kann
    again: Mutex<Option<Again>>,
    core: Weak<Core>,
}
enum Again {
    /// Tasten, wie sie waren
    Keys(String),
    /// Ein Auftrag: Der PC prüft wieder, ob gerade eine Frage offen ist
    Prompt(String),
}
impl Unsent {
    pub fn new(lost: leitung::Unsent, core: &Arc<Core>) -> Arc<Self> {
        let why = lost.why.key();
        let text = readable(&lost.text);
        let kept = lost.text.chars().count() as u64;
        // Halbes noch einmal zu schicken wäre ein anderer Befehl, und wer nur ansehen darf, bekommt dieselbe Absage wieder. Was einer Frage galt, träfe jetzt die nächste
        let again = (kept == lost.chars && !matches!(why, "remote.errRight" | "remote.errAsked")).then_some(Again::Keys(lost.text));
        Arc::new(Unsent { id: lost.pty_id, maybe: why == "remote.errLost", chars: text.chars().filter(|c| *c != '\n').count() as u64 + (lost.chars - kept), text, again: Mutex::new(again), core: Arc::downgrade(core), why: lost.why.into() })
    }
    /// Eine Antwort auf eine Frage. Noch einmal geschickt träfe sie vielleicht schon die nächste
    pub fn answer(pty: &str, keys: &str, why: leitung::Msg, core: &Arc<Core>) -> Arc<Self> {
        let text = readable(keys);
        let maybe = why.key() == "remote.errLost";
        Arc::new(Unsent { id: pty.into(), maybe, chars: text.chars().filter(|c| *c != '\n').count() as u64, text, again: Mutex::default(), core: Arc::downgrade(core), why: why.into() })
    }
    /// Ein Auftrag, der nicht abgeschickt wurde
    pub fn prompt(pty: &str, text: String, why: leitung::Msg, core: &Arc<Core>) -> Arc<Self> {
        // Dann steht der Text schon in der Eingabe am PC, und es fehlt nur das Enter. Noch einmal geschickt stünde er doppelt da
        let pasted = why.key() == "remote.errPasted";
        let shown = if pasted { "" } else { &text };
        Arc::new(Unsent {
            id: pty.into(),
            maybe: pasted || why.key() == "remote.errLost",
            chars: shown.chars().filter(|c| *c != '\n').count() as u64,
            text: format!("{shown}\n"),
            again: Mutex::new((!pasted && why.key() != "remote.errRight").then_some(Again::Prompt(text))),
            core: Arc::downgrade(core),
            why: why.into(),
        })
    }
}

#[uniffi::export]
impl Unsent {
    /// Kennung des Terminals (`Session.pty_id`)
    pub fn id(&self) -> String {
        self.id.clone()
    }
    /// Der Grund als Satz für den Menschen
    pub fn why(&self) -> Phrase {
        self.why.clone()
    }
    /// Ganz oder zum Teil ist es am PC, oder niemand weiß es, weil es dabei abriss. `why` sagt dann allein, was zu tun ist. Sonst ging es sicher nicht hinaus: Das sagt `app.unsent` vor dem Grund
    pub fn maybe_arrived(&self) -> bool {
        self.maybe
    }
    /// So viele lesbare Zeichen. 0: nur Tasten wie Enter oder Pfeile
    pub fn chars(&self) -> u64 {
        self.chars
    }
    /// Was da stand, ohne Steuerzeichen, höchstens 1 MB. Nur zeigen oder kopieren, wenn der Mensch es verlangt, und nie protokollieren: Es kann ein Passwort sein
    pub fn text(&self) -> String {
        self.text.clone()
    }
    /// Lohnt es sich, `app.sendAgain` anzubieten?
    pub fn can_send_again(&self) -> bool {
        lock(&self.again).is_some()
    }
    /// Schickt alles noch einmal, samt Enter und anderen Tasten. Wirkt nur einmal, auch wenn jemand doppelt drückt. Geht es wieder verloren, kommt ein neues `Watcher::unsent`
    pub fn send_again(&self) {
        let (Some(again), Some(core)) = (lock(&self.again).take(), self.core.upgrade()) else { return };
        let id = self.id.clone();
        rt().spawn(async move {
            let text = match again {
                Again::Prompt(text) => return prompt(&core, &id, text, now()).await,
                Again::Keys(text) => text,
            };
            // Ein Enter nach Eingefügtem braucht wieder seinen Abstand
            let end = format!("{PASTED}\r");
            let mut rest = text.as_str();
            while let Some(i) = rest.find(&end) {
                enter(&core, &id, Some(rest[..i + PASTED.len()].into()), now()).await;
                rest = &rest[i + end.len()..];
            }
            if !rest.is_empty() {
                drop(core.engine.write(&id, rest));
            }
        });
    }
}

/// Nur was ein Mensch lesen kann: ohne Folgen für Pfeiltasten und Einfügeklammern, und Gelöschtes ist gelöscht
fn readable(keys: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(keys.len()), keys.chars());
    while let Some(c) = rest.next() {
        match c {
            '\x1b' => match rest.next() {
                Some('[') => drop(rest.find(|c| ('@'..='~').contains(c))),
                Some('O') => drop(rest.next()),
                _ => {}
            },
            '\x7f' | '\x08' => drop(out.pop()),
            '\r' => out.push('\n'),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::readable;
    #[test]
    fn lesbar() {
        for (keys, text) in [("ls -la\r", "ls -la\n"), ("\x1b[200~zwei\nZeilen\x1b[201~\r", "zwei\nZeilen\n"), ("hallp\x7fo \x1b[A\x1bOB\x1b[1;5Cü\x03", "hallo ü"), ("\x7f\x1b", ""), ("\x1b[", ""), ("👋🏽\t", "👋🏽\t")] {
            assert_eq!(readable(keys), text, "{keys:?}");
        }
    }
}
