//! Eine Laufzeit für alles, was im Hintergrund geschieht. Zwei Arbeiter genügen: Gerechnet wird wenig, gewartet viel.
use std::{future::Future, pin::Pin, sync::OnceLock};
use tokio::{runtime::Runtime, task::JoinHandle};

pub type Fut<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub fn rt() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(16)
            .thread_name("werkbank")
            .enable_all()
            .build()
            .expect("Laufzeit")
    })
}
/// Läuft zu Ende, auch wenn die App nicht mehr darauf wartet: Ein halb geschickter Befehl wäre schlimmer als ein ungelesenes Ergebnis
pub async fn finish<T: Send + 'static>(f: impl Future<Output = T> + Send + 'static) -> T {
    unwrap(rt().spawn(f).await)
}
/// Bricht ab, sobald die App nicht mehr wartet. Für alles, was nur holt oder schickt, was sich wiederholen lässt
pub async fn while_wanted<T: Send + 'static>(f: impl Future<Output = T> + Send + 'static) -> T {
    let mut task = Leash(rt().spawn(f));
    unwrap((&mut task.0).await)
}
fn unwrap<T>(r: Result<T, tokio::task::JoinError>) -> T {
    match r {
        Ok(v) => v,
        // Ein Absturz in der Aufgabe wird zu einem hier, UniFFI macht daraus einen Fehler der App statt eines Hängers
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}
/// Eine Aufgabe, die mit diesem Wert endet
pub struct Leash<T>(pub JoinHandle<T>);
impl<T> Drop for Leash<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
/// Ruft in die App hinein. Wirft sie dabei, macht UniFFI daraus eine Panik; sie darf nur diesen einen Aufruf kosten, nicht den Thread, von dem er kommt
pub fn shield(f: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
}
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
