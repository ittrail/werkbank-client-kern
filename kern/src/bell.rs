//! Meldet der App, was sich geändert hat. Eigener Thread, damit nie jemand unter einer Sperre oder auf einem Netz-Thread in die App hineinruft.
use crate::{
    rt::shield,
    traits::Watcher,
    types::{MessageKind, Part, Phrase},
    unsent::Unsent,
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

/// Eine erste Änderung kommt gleich, weitere danach höchstens in diesem Abstand. Schneller liest niemand, und jede kostet die App ein neues Bild
const GAP: Duration = Duration::from_millis(250);
/// Was zusammengehört, trifft oft ein paar Millisekunden auseinander ein
const GATHER: Duration = Duration::from_millis(12);
/// Dieselbe Meldung nicht im Sekundentakt: Beim Abriss scheitert oft vieles auf einmal
const AGAIN: Duration = Duration::from_secs(5);

enum Ring {
    Changed(Part),
    Message(MessageKind, Phrase),
    Unsent(Arc<Unsent>),
}
#[derive(Clone)]
pub struct Bell(Sender<Ring>);

const ALL: [Part; 7] = [Part::Sessions, Part::Finds, Part::Apps, Part::Terms, Part::Peers, Part::Pairing, Part::Settings];

impl Bell {
    pub fn new(watcher: Arc<dyn Watcher>) -> Self {
        let (tx, rx) = channel();
        thread::Builder::new().name("werkbank-glocke".into()).spawn(move || run(&rx, &*watcher)).expect("Thread");
        Bell(tx)
    }
    pub fn changed(&self, part: Part) {
        let _ = self.0.send(Ring::Changed(part));
    }
    pub fn message(&self, kind: MessageKind, phrase: Phrase) {
        let _ = self.0.send(Ring::Message(kind, phrase));
    }
    pub fn unsent(&self, lost: Arc<Unsent>) {
        let _ = self.0.send(Ring::Unsent(lost));
    }
}

/// Endet, sobald der letzte Absender weg ist
fn run(rx: &Receiver<Ring>, watcher: &dyn Watcher) {
    let (mut dirty, mut due, mut last) = ([false; 7], None::<Instant>, None::<Instant>);
    let mut told: HashMap<String, Instant> = HashMap::new();
    loop {
        let ring = match due {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        match ring {
            Ok(Ring::Changed(p)) => {
                dirty[ALL.iter().position(|x| *x == p).unwrap_or(0)] = true;
                let soon = Instant::now() + GATHER;
                due.get_or_insert_with(|| last.map_or(soon, |l| soon.max(l + GAP)));
            }
            Ok(Ring::Message(kind, phrase)) => {
                let key = format!("{phrase:?}");
                let now = Instant::now();
                told.retain(|_, at| now.duration_since(*at) < AGAIN);
                if let std::collections::hash_map::Entry::Vacant(free) = told.entry(key) {
                    free.insert(now);
                    shield(|| watcher.message(kind, phrase));
                }
            }
            // Jedes zählt, auch wenn der Grund derselbe ist: Der Text ist ein anderer
            Ok(Ring::Unsent(lost)) => shield(|| watcher.unsent(lost)),
            Err(RecvTimeoutError::Timeout) => {
                let parts = ALL.iter().zip(&dirty).filter(|(_, d)| **d).map(|(p, _)| *p).collect();
                (dirty, due, last) = ([false; 7], None, Some(Instant::now()));
                shield(|| watcher.changed(parts));
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Log(Mutex<Vec<Vec<Part>>>, Mutex<u32>);
    impl Watcher for Log {
        fn changed(&self, parts: Vec<Part>) {
            self.0.lock().unwrap().push(parts);
        }
        fn message(&self, _: MessageKind, _: Phrase) {
            *self.1.lock().unwrap() += 1;
        }
        fn unsent(&self, _: Arc<Unsent>) {}
    }
    #[test]
    fn bundles() {
        let log = Arc::new(Log::default());
        let bell = Bell::new(log.clone());
        for _ in 0..50 {
            bell.changed(Part::Sessions);
            bell.changed(Part::Peers);
            bell.message(MessageKind::Error, crate::say::say("remote.errLost"));
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(400));
        let calls = log.0.lock().unwrap();
        assert!(calls.len() >= 2 && calls.len() <= 5, "{}", calls.len());
        assert_eq!(calls[0], [Part::Sessions, Part::Peers]);
        assert_eq!(*log.1.lock().unwrap(), 1);
    }
}
