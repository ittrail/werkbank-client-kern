//! Nachgespielte Terminals der Demo: ein Claude Code, das wartet, arbeitet und antwortet, und eine Eingabezeile, PowerShell oder bash. Sie zeichnen wirklich mit Steuerfolgen,
//! damit sich an ihnen prüfen lässt, was die Terminals der Apps können müssen: Rollspeicher, Neuzeichnen, Einfügen, Tasten, Größe.
use crate::{
    demo::{Stage, Watch},
    rt::now,
};
use leitung::{Attention, Live, LiveStatus, Msg, Os, Place, Reason, Result, Submitted, TermExit, TermInfo, TermSink};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot,
    },
    time::{Instant, sleep_until},
};

const GREEN: &str = "\x1b[38;2;140;203;155m";
const DIM: &str = "\x1b[38;2;126;140;131m";
const ORANGE: &str = "\x1b[38;2;222;135;95m";
const YELLOW: &str = "\x1b[38;2;233;196;106m";
const BLUE: &str = "\x1b[38;2;150;170;245m";
const BOLD: &str = "\x1b[1m";
const OFF: &str = "\x1b[0m";
/// So viele Zeilen behält ein Terminal
const KEEP: usize = 2000;

pub enum Opening {
    /// Arbeitet schon: Bildschirm vom Desktop, dann geht es weiter
    Busy(Vec<String>),
    /// Fragt um Erlaubnis
    Asking,
    /// Ist fertig: true = Mensch
    Ready(Vec<(bool, String)>),
    /// Eben geöffnet, vielleicht gleich mit einer Nachricht
    Woken(Vec<(bool, String)>, String),
    /// Zum Zusehen, die Größe bestimmt der PC
    Film(Vec<String>),
    Shell(String),
}
pub enum To {
    Attach(u64, Arc<dyn TermSink>),
    Detach(u64),
    Write(String),
    Submit(String, oneshot::Sender<Result<Submitted>>),
    Size(u16, u16),
    End,
}
pub struct Pty {
    pub info: TermInfo,
    pub to: UnboundedSender<To>,
}
static NEXT: AtomicU64 = AtomicU64::new(1);
impl Pty {
    pub fn open(stage: Weak<Stage>, info: TermInfo, cwd: String, (pc, os): (String, Os), size: (u16, u16), how: Opening) -> Self {
        let (to, rx) = unbounded_channel();
        let mut p = Play {
            stage, id: info.id.clone(), session: info.session_id.clone(), cwd, pc, windows: os == Os::Windows, sinks: Vec::new(), size,
            // Was die App selbst geöffnet hat, richtet sich von Anfang an nach ihr
            wish: matches!(how, Opening::Woken(..) | Opening::Shell(_)).then_some(size),
            mine: matches!(how, Opening::Woken(..) | Opening::Shell(_)),
            log: Vec::new(), input: String::new(), pasting: false, rest: String::new(), busy: None, asking: None, more: false, second: false, steps: VecDeque::new(), row: 0, shell: None, waits: false, burst: false,
        };
        tokio::spawn(async move {
            p.begin(how);
            p.run(rx).await;
        });
        Pty { info, to }
    }
    pub fn attach(&self, sink: Arc<dyn TermSink>) -> Watch {
        let id = NEXT.fetch_add(1, Relaxed);
        let _ = self.to.send(To::Attach(id, sink));
        Watch { id, to: self.to.clone() }
    }
}
impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.to.send(To::End);
    }
}
/// Dieses Terminal gibt es nicht (mehr). Wer es wissen kann, sagt es dieser Senke
pub fn nobody(sink: Option<Arc<dyn TermSink>>) -> Watch {
    let (to, _) = unbounded_channel();
    if let Some(sink) = sink {
        tokio::spawn(async move { sink.away() });
    }
    Watch { id: 0, to }
}

enum Step {
    Say(String),
    Ask,
    Done(String),
}
struct Play {
    stage: Weak<Stage>,
    id: String,
    session: String,
    cwd: String,
    /// Name des PCs, der die Größe bestimmt, solange hier niemand tippt
    pc: String,
    windows: bool,
    sinks: Vec<(u64, Arc<dyn TermSink>)>,
    size: (u16, u16),
    wish: Option<(u16, u16)>,
    mine: bool,
    /// Fertige Zeilen, ohne Umbruch
    log: Vec<String>,
    input: String,
    pasting: bool,
    /// Angefangene Steuerfolge am Ende der letzten Eingabe
    rest: String,
    busy: Option<Instant>,
    /// Gewählte Antwort
    asking: Option<usize>,
    /// Nach dem Ja kommt sofort die nächste Frage
    more: bool,
    /// Gefragt wird nach dem zweiten Befehl
    second: bool,
    /// Die Freigabe ging schon einmal beim Abschicken auf. Beim zweiten Mal nicht mehr, sonst käme derselbe Auftrag nie durch
    burst: bool,
    steps: VecDeque<(Instant, Step)>,
    /// Zeile des Cursors im Kasten unten
    row: usize,
    /// Zeile, die gerade getippt wird: Dann ist es eine Eingabezeile
    shell: Option<String>,
    /// Die Schritte beginnen erst, wenn jemand hinsieht
    waits: bool,
}
/// Bricht an Wörtern um, wie Claude Code es tut, und rückt weitere Zeilen so weit ein wie den Text nach dem Zeichen davor. Farben zählen nicht mit
fn wrap(text: &str, wide: usize) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    for (i, line) in text.split("\r\n").enumerate() {
        if i > 0 {
            out += "\r\n";
        }
        // Einzug: Leerzeichen, dann ein Zeichen wie ● ⎿ > ❯ oder eine Nummer, dann wieder Leerzeichen
        let plain = bare(line);
        let start = plain.find(|c| c != ' ').unwrap_or(0);
        let mark = plain[start..].split(' ').next().filter(|m| matches!(*m, "●" | "⎿" | ">" | "❯" | "-") || m.strip_suffix('.').is_some_and(|n| n.parse::<u8>().is_ok()));
        let hang = mark.map_or(start, |m| {
            let after = &plain[start + m.len()..];
            let gap = after.len() - after.trim_start_matches(' ').len();
            // Vor einer Auswahl steht der Pfeil, dann erst die Nummer
            start + m.chars().count() + gap + if m == "❯" { 3 } else { 0 }
        });
        let hang = if hang * 2 < wide { hang } else { 0 };
        let mut col = 0;
        for word in line.split_inclusive(' ') {
            let n = bare(word).trim_end().chars().count();
            if col > hang && col + n > wide {
                while out.ends_with(' ') {
                    out.pop();
                }
                out += "\r\n";
                out += &" ".repeat(hang);
                col = hang;
            }
            // Was in keine Zeile passt, etwa ein Pfad, wird mitten darin geteilt
            let mut code = false;
            for c in word.chars() {
                match c {
                    '\x1b' => code = true,
                    _ if code => code = c != 'm',
                    ' ' if col >= wide => continue,
                    _ => {
                        if col >= wide {
                            out += "\r\n";
                            out += &" ".repeat(hang);
                            col = hang;
                        }
                        col += 1;
                    }
                }
                out.push(c);
            }
        }
    }
    out
}
/// Ohne Farben
fn bare(s: &str) -> String {
    let mut code = false;
    s.chars().filter(|c| match c { '\x1b' => { code = true; false } 'm' if code => { code = false; false } _ => !code }).collect()
}

impl Play {
    fn l<'a>(&self, de: &'a str, en: &'a str) -> &'a str {
        if self.stage.upgrade().is_some_and(|s| s.en) { en } else { de }
    }
    fn begin(&mut self, how: Opening) {
        match how {
            Opening::Busy(lines) => {
                self.log = lines;
                // Der mitgelieferte Bildschirm endet mit seinem eigenen Kasten; hier zeichnet ihn das Terminal selbst
                if let Some(i) = self.log.iter().rposition(|l| l.contains("⎿")) {
                    self.log.truncate(i + 1);
                }
                self.log.push(String::new());
                self.busy = Some(Instant::now() - Duration::from_secs(64));
                self.waits = true;
                self.plan(&[
                    (6000, Step::Say(format!("{GREEN}●{OFF} {}\r\n", self.l("Die Gruppierung stimmt. Jetzt kommt die Anzeige dran.", "The grouping is right. Now for the display.")))),
                    (5000, Step::Say(format!("{GREEN}●{OFF} {BOLD}Update{OFF}(web/alarm/List.tsx)\r\n  {DIM}⎿  {}{OFF}\r\n", self.l("22 Zeilen dazu, 9 entfernt", "Added 22 lines, removed 9")))),
                    (7000, Step::Say(format!("{GREEN}●{OFF} {BOLD}Bash{OFF}(npm test)\r\n  {DIM}⎿  {}{OFF}\r\n", self.l("112 bestanden, 0 fehlgeschlagen", "112 passed, 0 failed")))),
                    (6000, Step::Say(format!("{GREEN}●{OFF} {BOLD}Bash{OFF}(npm run build)\r\n  {DIM}⎿  {}{OFF}\r\n", self.l("fertig in 4,1 s", "built in 4.1 s")))),
                    (4000, Step::Done(self.l("Pro Stütze steht jetzt nur die letzte Meldung, ein Antippen klappt die früheren auf. Alle Tests laufen durch.", "Each tower now shows only its latest alarm, and a tap unfolds the earlier ones. All tests pass.").into())),
                ]);
            }
            Opening::Asking => {
                self.log.push(format!("{DIM}> {OFF}{}", self.l("mach aus dem schichtprotokoll eine pdf, a4, mit platz für die unterschrift", "turn the shift log into a pdf, a4, with room for the signature")));
                self.log.push(String::new());
                self.log.push(format!("{GREEN}●{OFF} {}", self.l("Die Vorlage steht. Zum Prüfen erzeuge ich eine Probeseite mit den Daten von gestern.", "The template is ready. To check it I will create a sample page with yesterday's data.")));
                self.log.push(String::new());
                self.asking = Some(0);
            }
            Opening::Ready(old) => self.tell(&old),
            Opening::Film(lines) => {
                self.log = lines;
                if let Some(i) = self.log.iter().rposition(|l| l.contains("⎿")) {
                    self.log.truncate(i + 1);
                }
                self.log.push(String::new());
                self.busy = Some(Instant::now());
                self.waits = true;
                self.film(12);
            }
            Opening::Woken(old, prompt) => {
                self.tell(&old);
                self.live(LiveStatus::Idle);
                if !prompt.is_empty() {
                    self.submit(prompt);
                }
            }
            Opening::Shell(command) => {
                let title = if self.windows { "Windows PowerShell\r\n" } else { "" };
                self.log.push(format!("{title}{}\r\n", self.l("Nachgestellt für die Beispieldaten", "Recreated for the sample data")));
                self.shell = Some(String::new());
                if !command.is_empty() {
                    self.keys(&format!("{command}\r"));
                }
            }
        }
    }
    fn film(&mut self, from: u32) {
        let steps: Vec<(u64, Step)> = (0..20).map(|i| (3500, Step::Say(format!("{GREEN}●{OFF} {BOLD}Bash{OFF}(python {} {})\r\n  {DIM}⎿  {}{OFF}\r\n", self.l("vorschau.py --rolle", "preview.py --reel"), from + i, self.l("Bild 48 gespeichert, Startband erkannt", "frame 48 saved, leader detected"))))).collect();
        self.plan(&steps.into_iter().collect::<Vec<_>>());
    }
    fn tell(&mut self, old: &[(bool, String)]) {
        for (you, text) in old {
            let text = text.replace('\n', "\r\n  ");
            self.log.push(if *you { format!("{DIM}> {OFF}{text}\r\n") } else { format!("{GREEN}●{OFF} {text}\r\n") });
        }
    }
    fn plan(&mut self, steps: &[(u64, Step)]) {
        let mut at = self.steps.back().map_or_else(Instant::now, |s| s.0);
        for (ms, s) in steps {
            at += Duration::from_millis(*ms);
            self.steps.push_back((at, match s {
                Step::Say(x) => Step::Say(x.clone()),
                Step::Ask => Step::Ask,
                Step::Done(x) => Step::Done(x.clone()),
            }));
        }
    }

    /* ------------------------------------------------------------ Ablauf */

    async fn run(&mut self, mut rx: UnboundedReceiver<To>) {
        let mut tick = Instant::now() + Duration::from_secs(1);
        loop {
            let due = self.steps.front().filter(|_| !self.waits).map(|s| s.0);
            tokio::select! {
                got = rx.recv() => match got {
                    None | Some(To::End) => break,
                    Some(x) => self.take(x),
                },
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    if let Some((_, step)) = self.steps.pop_front() {
                        self.step(step);
                    }
                }
                () = sleep_until(tick), if self.busy.is_some() && !self.sinks.is_empty() => {
                    tick = Instant::now() + Duration::from_secs(1);
                    let s = self.erase() + &self.below();
                    self.out(&s);
                }
            }
        }
        for (_, s) in &self.sinks {
            s.ended(0);
        }
    }
    fn take(&mut self, x: To) {
        match x {
            To::Attach(id, sink) => {
                if std::mem::take(&mut self.waits) {
                    // Die Uhr der Schritte läuft ab jetzt
                    let late = self.steps.front().map_or(Duration::ZERO, |s| Instant::now().saturating_duration_since(s.0 - Duration::from_millis(2500)));
                    self.steps.iter_mut().for_each(|s| s.0 += late);
                }
                sink.reset();
                sink.size(self.size.0, self.size.1, self.fits(), &self.pc);
                sink.data(&self.full());
                sink.caught_up();
                self.sinks.push((id, sink));
            }
            To::Detach(id) => self.sinks.retain(|s| s.0 != id),
            To::Size(cols, rows) => {
                self.wish = Some((cols, rows));
                self.settle();
            }
            To::Write(text) => {
                if !std::mem::replace(&mut self.mine, true) {
                    self.settle();
                }
                self.keys(&text);
            }
            To::Submit(text, tell) => {
                // Mit diesen Worten geht die Freigabe genau beim Abschicken auf: So lässt sich ansehen, was die App dann sagt
                if self.asking.is_none() && !self.burst && text.to_lowercase().contains(self.l("erlaubnis sofort", "permission now")) {
                    self.burst = true;
                    self.steps.clear();
                    self.step(Step::Ask);
                }
                let _ = tell.send(if self.asking.is_some() { Err(Msg::with("remote.errAsks", "name", self.pc.as_str()).into()) } else { Ok(Submitted::Sent) });
                if self.asking.is_none() {
                    self.take(To::Write(if text.is_empty() { "\r".into() } else { format!("\x1b[200~{text}\x1b[201~\r") }));
                }
            }
            To::End => {}
        }
    }
    fn fits(&self) -> bool {
        self.wish == Some(self.size)
    }
    /// Gleicht die Größe an, wenn dieses Gerät sie bestimmt, und sagt in jedem Fall, was gilt
    fn settle(&mut self) {
        let new = self.wish.filter(|w| self.mine && *w != self.size);
        if let Some(w) = new {
            self.size = w;
        }
        for (_, s) in &self.sinks {
            s.size(self.size.0, self.size.1, self.fits(), &self.pc);
        }
        // Claude zeichnet nach einer neuen Größe alles neu
        if new.is_some() && self.shell.is_none() {
            let s = self.full();
            self.out(&s);
        }
    }
    fn out(&self, s: &str) {
        for (_, sink) in &self.sinks {
            sink.data(s);
        }
    }

    /* ------------------------------------------------------------ Zeichnen */

    fn full(&mut self) -> String {
        let mut s = String::from("\x1b[?2004h\x1b[2J\x1b[3J\x1b[H");
        for l in &self.log {
            s += &self.fit(l);
            s += "\r\n";
        }
        s + &match &self.shell {
            Some(line) => format!("{}{line}", self.prompt()),
            None => self.below(),
        }
    }
    /// Eine fertige Zeile, wie sie bei dieser Breite dasteht. Eine Shell bricht nicht an Wörtern um
    fn fit(&self, line: &str) -> String {
        if self.shell.is_some() { line.into() } else { wrap(line, usize::from(self.size.0).max(20)) }
    }
    fn erase(&self) -> String {
        if self.row > 0 { format!("\r\x1b[{}A\x1b[J", self.row) } else { "\r\x1b[J".into() }
    }
    /// Was unter dem Verlauf steht: Eingabekasten oder Frage. Merkt sich, in welcher Zeile der Cursor danach steht
    fn below(&mut self) -> String {
        let wide = usize::from(self.size.0).max(20);
        let mut lines: Vec<String> = Vec::new();
        if let Some(picked) = self.asking {
            let options = [self.l("Ja", "Yes").to_string(), format!("{} {}", self.l("Ja, und bei npm run nicht mehr fragen in", "Yes, and don't ask again for npm run in"), self.cwd), self.l("Nein, und sag Claude, was es anders machen soll (Esc)", "No, and tell Claude what to do differently (Esc)").to_string()];
            lines.push(format!("{BLUE}{}{OFF}", "─".repeat(wide)));
            lines.push(format!(" {BLUE}{BOLD}{}{OFF}", self.l("Befehl ausführen", "Bash command")));
            lines.push(String::new());
            let (command, why) = self.command();
            lines.push(format!("   {command}"));
            lines.push(format!("   {DIM}{why}{OFF}"));
            lines.push(String::new());
            lines.push(format!(" {}", self.l("Darf ich das ausführen?", "Do you want to proceed?")));
            for (i, o) in options.iter().enumerate() {
                lines.push(if i == picked { format!(" {BLUE}❯ {}. {o}{OFF}", i + 1) } else { format!("   {}. {o}", i + 1) });
            }
            let s = wrap(&lines.join("\r\n"), wide);
            self.row = s.matches("\r\n").count();
            return format!("\x1b[?25l{s}");
        }
        if let Some(since) = self.busy {
            let s = since.elapsed().as_secs();
            let sign = ["✳", "✢", "✶", "✻"][s as usize % 4];
            let esc = if wide < 40 { String::new() } else { format!(" · {}", self.l("Esc bricht ab", "Esc to interrupt")) };
            lines.push(format!("{ORANGE}{sign} {}…{OFF} {DIM}({s} s{esc}){OFF}", self.l("Arbeitet", "Working")));
            lines.push(String::new());
        }
        lines.push(format!("{DIM}{}{OFF}", "─".repeat(wide)));
        // Selbst umbrechen: Nur so ist bekannt, wie viele Zeilen der Kasten hat
        let mut col = 2;
        let mut line = String::from("> ");
        for c in self.input.chars() {
            if c == '\n' || col + 1 >= wide {
                lines.push(std::mem::replace(&mut line, "  ".into()));
                col = 2;
                if c == '\n' {
                    continue;
                }
            }
            line.push(c);
            col += 1;
        }
        lines.push(line);
        self.row = lines.len() - 1;
        lines.push(format!("{DIM}{}{OFF}", "─".repeat(wide)));
        let note = self.l("Beispieldaten, kein echter Agent", "Sample data, no real agent");
        lines.push(format!("{DIM}  {}{OFF}", if note.len() + 2 < wide { note } else { note.split(',').next().unwrap_or(note) }));
        format!("\x1b[?25h{}\x1b[2A\r\x1b[{col}C", lines.join("\r\n"))
    }
    /// Befehl und wozu er dient
    fn command(&self) -> (&'static str, &'static str) {
        if self.second {
            (self.l("npm run versand -- --an=schichtleitung", "npm run send -- --to=shift-lead"), self.l("Schichtprotokoll an die Schichtleitung schicken", "Send the shift log to the shift lead"))
        } else {
            (self.l("npm run bericht -- --probe", "npm run report -- --sample"), self.l("Probeseite des Schichtprotokolls als PDF erzeugen", "Create a sample page of the shift log as PDF"))
        }
    }
    fn say(&mut self, line: String) {
        let erase = self.erase();
        self.log.push(line);
        if self.log.len() > KEEP {
            self.log.drain(..KEEP / 4);
        }
        let s = erase + &self.log.last().map_or(String::new(), |l| self.fit(l)) + "\r\n" + &self.below();
        self.out(&s);
    }
    fn redraw(&mut self) {
        let s = self.erase() + &self.below();
        self.out(&s);
    }

    /* ------------------------------------------------------------ Eingaben */

    fn keys(&mut self, text: &str) {
        let all = std::mem::take(&mut self.rest) + text;
        let mut s = all.as_str();
        while !s.is_empty() {
            if let Some(r) = s.strip_prefix("\x1b[200~") {
                (self.pasting, s) = (true, r);
                continue;
            }
            if let Some(r) = s.strip_prefix("\x1b[201~") {
                (self.pasting, s) = (false, r);
                continue;
            }
            if s.len() > 1 && s.starts_with('\x1b') && (["\x1b[200~", "\x1b[201~"].iter().any(|m| m.starts_with(s))) {
                self.rest = s.into();
                break;
            }
            // Eine andere Steuerfolge: bis zu ihrem Schlussbuchstaben
            if let Some(r) = s.strip_prefix("\x1b[").or_else(|| s.strip_prefix("\x1bO")) {
                let end = r.find(|c: char| ('@'..='~').contains(&c)).map_or(r.len(), |i| i + 1);
                self.key(&r[..end]);
                s = &r[end..];
                continue;
            }
            let c = s.chars().next().unwrap_or_default();
            s = &s[c.len_utf8()..];
            self.char(c);
        }
        if self.shell.is_none() {
            self.redraw();
        }
    }
    /// Pfeiltasten
    fn key(&mut self, name: &str) {
        if let Some(i) = self.asking {
            self.asking = Some(match name {
                "A" => (i + 2) % 3,
                "B" => (i + 1) % 3,
                _ => i,
            });
        }
    }
    fn char(&mut self, c: char) {
        if self.shell.is_some() {
            return self.shell_char(c);
        }
        if let Some(i) = self.asking {
            match c {
                '1' | '2' => self.answer(true),
                '\r' => self.answer(i < 2),
                '3' | '\x1b' => self.answer(false),
                _ => {}
            }
            return;
        }
        match c {
            '\r' | '\n' if self.pasting => self.input.push('\n'),
            '\n' => self.input.push('\n'),
            '\r' => {
                let text = std::mem::take(&mut self.input);
                if !text.trim().is_empty() {
                    self.submit(text.trim().to_string());
                }
            }
            '\x7f' | '\x08' => {
                self.input.pop();
            }
            '\x03' => self.input.clear(),
            '\x1b' if self.busy.is_some() => {
                self.steps.clear();
                self.busy = None;
                let line = format!("  {DIM}⎿  {}{OFF}\r\n", self.l("Unterbrochen. Was soll Claude stattdessen tun?", "Interrupted. What should Claude do instead?"));
                self.say(line);
                self.live(LiveStatus::Idle);
            }
            c if !c.is_control() => self.input.push(c),
            _ => {}
        }
    }
    fn answer(&mut self, yes: bool) {
        let erase = self.erase();
        self.asking = None;
        self.row = 0;
        let line = format!("{GREEN}●{OFF} {BOLD}Bash{OFF}({})", self.command().0);
        self.log.push(line.clone());
        // Zwei Fragen hintereinander: In der Liste ändert sich dazwischen nichts, wie bei Claude
        self.second = std::mem::take(&mut self.more) && yes;
        self.asking = self.second.then_some(0);
        self.busy = (yes && !self.second).then(Instant::now);
        let s = erase + &self.fit(&line) + "\r\n" + &self.below();
        self.out(&s);
        if self.second {
            return;
        }
        if yes {
            self.live(LiveStatus::Busy);
            self.plan(&[
                (1800, Step::Say(format!("  {DIM}⎿  {}{OFF}\r\n", self.l("Probeseite gespeichert: bericht\\probe.pdf (1 Seite, 38 KB)", "Sample page saved: report\\sample.pdf (1 page, 38 KB)")))),
                (2600, Step::Done(self.l("Die Probeseite ist fertig. Datum und Schicht stehen oben, darunter ist Platz für neun Zeilen, unten rechts für die Unterschrift.\n\nSoll die Liste der Störcodes auf die Rückseite?", "The sample page is ready. Date and shift are at the top, below that there is room for nine lines, and for the signature at the bottom right.\n\nShould the list of fault codes go on the back?").into())),
            ]);
        } else {
            let line = format!("  {DIM}⎿  {}{OFF}\r\n", self.l("Abgelehnt. Was soll Claude stattdessen tun?", "Declined. What should Claude do instead?"));
            self.say(line);
            self.live(LiveStatus::Idle);
        }
    }
    fn submit(&mut self, text: String) {
        if let Some(s) = self.stage.upgrade() {
            s.say(&self.session, true, &text, 0);
            s.edit(|w| w.session(&self.session, |x| (x.last_prompt, x.last_activity, x.limit) = (text.clone(), now(), None)));
        }
        let line = format!("{DIM}> {OFF}{}\r\n", text.replace('\n', "\r\n  "));
        self.say(line);
        // Während sie arbeitet, reiht sich die Nachricht hinten ein
        self.steps.retain(|s| !matches!(s.1, Step::Done(_)));
        self.busy.get_or_insert_with(Instant::now);
        self.live(LiveStatus::Busy);
        // Mit diesem Wort lässt sich die Freigabe noch einmal ansehen
        let ask = text.to_lowercase().contains(self.l("erlaubnis", "permission"));
        self.more = text.to_lowercase().contains(self.l("zwei erlaubnisse", "two permissions"));
        let mut steps = vec![
            (900, Step::Say(format!("{GREEN}●{OFF} {}\r\n", self.l("Ich sehe mir das an.", "Let me take a look.")))),
            (1100, Step::Say(format!("{GREEN}●{OFF} {BOLD}Read{OFF}(README.md)\r\n  {DIM}⎿  {}{OFF}\r\n", self.l("86 Zeilen gelesen", "Read 86 lines")))),
        ];
        steps.push(if ask {
            (900, Step::Ask)
        } else {
            (1700, Step::Done(self.l("Das hier sind Beispieldaten, deshalb habe ich nichts davon wirklich getan. Verbunden mit deinem PC liest Claude an dieser Stelle deine Nachricht und arbeitet dort weiter, auch wenn du das Handy weglegst.", "This is sample data, so I have not really done any of it. Connected to your PC, Claude reads your message at this point and keeps working there, even when you put the phone away.").into()))
        });
        self.plan(&steps);
    }
    fn step(&mut self, step: Step) {
        match step {
            Step::Say(line) => self.say(line),
            Step::Ask => {
                let erase = self.erase();
                (self.busy, self.asking) = (None, Some(0));
                let s = erase + &self.below();
                self.out(&s);
                self.live(LiveStatus::Waiting);
            }
            Step::Done(text) => {
                self.busy = None;
                let line = format!("{GREEN}●{OFF} {}\r\n", text.replace('\n', "\r\n  "));
                self.say(line);
                if let Some(s) = self.stage.upgrade() {
                    s.say(&self.session, false, &text, 3);
                }
                self.live(LiveStatus::Idle);
            }
        }
        if self.steps.is_empty() && self.busy.is_some() {
            self.film(32);
        }
    }
    /// Der Zustand in der Liste zieht mit
    fn live(&self, status: LiveStatus) {
        let Some(stage) = self.stage.upgrade() else { return };
        let looking = !self.sinks.is_empty();
        stage.edit(|w| {
            w.session(&self.session, |s| {
                let was = s.live.as_ref().map(|l| l.status);
                s.pty_id = Some(self.id.clone());
                s.live = Some(Live { status, waiting_for: (status == LiveStatus::Waiting).then(|| "permission prompt".into()), place: Place::Here, started_at: s.live.as_ref().map_or_else(now, |l| l.started_at), status_at: now(), mem_mb: Some(352.0) });
                s.icon = if status == LiveStatus::Busy { "◐" } else { "✳" }.into();
                s.attention = match status {
                    LiveStatus::Waiting => Some(Attention { reason: Reason::Waiting, at: now() }),
                    // Fertig geworden, und niemand hat zugesehen
                    LiveStatus::Idle if was == Some(LiveStatus::Busy) && !looking => Some(Attention { reason: Reason::Done, at: now() }),
                    _ => None,
                };
                if status != LiveStatus::Idle || was == Some(LiveStatus::Busy) {
                    s.last_activity = now();
                }
            });
        });
    }

    /* ------------------------------------------------------------ Eingabezeile */

    fn prompt(&self) -> String {
        if self.windows { format!("PS {}> ", self.cwd) } else { format!("{GREEN}eva@{}{OFF}:{BLUE}{}{OFF}$ ", self.l("buero", "office"), self.cwd) }
    }

    fn shell_char(&mut self, c: char) {
        let Some(mut line) = self.shell.take() else { return };
        let mut echo = String::new();
        match c {
            '\r' | '\n' => {
                let run = std::mem::take(&mut line);
                self.log.push(format!("{}{run}", self.prompt()));
                self.shell = Some(line);
                return self.execute(run.trim());
            }
            '\x7f' | '\x08' if line.pop().is_some() => echo += "\x08 \x08",
            '\x03' => {
                self.log.push(format!("{}{line}^C", self.prompt()));
                line.clear();
                echo = format!("^C\r\n{}", self.prompt());
            }
            c if !c.is_control() => {
                line.push(c);
                echo.push(c);
            }
            _ => {}
        }
        self.shell = Some(line);
        self.out(&echo);
    }
    fn execute(&mut self, line: &str) {
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        let mut end = false;
        let text = match name.to_lowercase().as_str() {
            "" => String::new(),
            "cls" | "clear" => {
                self.log.clear();
                let s = self.full();
                return self.out(&s);
            }
            "exit" => {
                end = true;
                String::new()
            }
            "ls" | "dir" if !self.windows => format!("{BLUE}server{OFF}  {BLUE}web{OFF}  package.json  README.md"),
            "pwd" if !self.windows => self.cwd.clone(),
            "dir" | "ls" | "gci" => format!("\r\n    {}: {}\r\n\r\n{GREEN}Mode                 LastWriteTime         Length Name\r\n----                 -------------         ------ ----{OFF}\r\nd----          21.12.2026    16:40                {BLUE}server{OFF}\r\nd----          22.12.2026    09:12                {BLUE}web{OFF}\r\n-a---          18.12.2026    11:03           1412 package.json\r\n-a---          22.12.2026    17:55           2380 README.md\r\n", self.l("Verzeichnis", "Directory"), self.cwd),
            "pwd" | "gl" => format!("\r\nPath\r\n----\r\n{}\r\n", self.cwd),
            "cd" | "sl" if rest == ".." => {
                if let Some(i) = self.cwd.rfind(['\\', '/']).filter(|i| *i > if self.windows { 2 } else { 0 }) {
                    self.cwd.truncate(i);
                }
                String::new()
            }
            "cd" | "sl" if !rest.is_empty() => {
                self.cwd = crate::demo::join(&self.cwd, rest.trim_matches(['.', '\\', '/', '"']));
                String::new()
            }
            "echo" | "write-host" => rest.trim_matches(['"', '\'']).to_string(),
            "git" if rest.starts_with("status") => format!("On branch main\r\nChanges not staged for commit:\r\n        {YELLOW}modified:   server/alarm/group.ts\r\n        modified:   web/alarm/List.tsx{OFF}\r\n"),
            _ => format!("{YELLOW}{}{OFF}", if self.stage.upgrade().is_some_and(|s| s.en) { format!("Sample data: \"{name}\" was not run. Try dir, cd, echo, git status or exit.") } else { format!("Beispieldaten: „{name}“ wurde nicht ausgeführt. Versuch es mit dir, cd, echo, git status oder exit.") }),
        };
        if !text.is_empty() {
            self.log.push(text.clone());
        }
        let text = if text.is_empty() { "\r\n".into() } else { format!("\r\n{text}\r\n") };
        self.out(&if end { text } else { text + &self.prompt() });
        if let Some(s) = self.stage.upgrade().filter(|_| end) {
            // Mit dem Eintrag endet auch dieses Terminal
            let _gone = s.edit(|w| w.close(&self.id));
            s.events.exit(TermExit { pty_id: self.id.clone(), session_id: String::new(), code: 0, early: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bricht_an_woertern_um() {
        let plain = |s: &str, wide| wrap(s, wide).split("\r\n").map(bare).collect::<Vec<_>>();
        assert_eq!(plain(&format!("{GREEN}●{OFF} Die Vorlage steht. Zum Prüfen\r\n\r\nkurz"), 20), ["● Die Vorlage steht.", "  Zum Prüfen", "", "kurz"]);
        assert_eq!(plain(&format!("  {DIM}⎿  Probeseite gespeichert: bericht{OFF}"), 24), ["  ⎿  Probeseite", "     gespeichert:", "     bericht"]);
        // Gewählt oder nicht, der Text steht untereinander
        assert_eq!(plain(&format!(" {BLUE}❯ 1. Ja, und nicht mehr fragen{OFF}"), 20), [" ❯ 1. Ja, und nicht", "      mehr fragen"]);
        assert_eq!(plain("   2. Ja, und nicht mehr fragen", 20), ["   2. Ja, und nicht", "      mehr fragen"]);
        // Ein Pfad passt in keine Zeile, und was genau passt, bleibt ganz
        assert_eq!(plain("> C:\\Projects\\seilbahn-leitstand", 20), ["> C:\\Projects\\seilba", "  hn-leitstand"]);
        assert_eq!(plain(&"─".repeat(20), 20).len(), 1);
        assert_eq!(wrap(&format!("{BOLD}eins zwei{OFF}"), 6), format!("{BOLD}eins\r\nzwei{OFF}"));
    }
}
