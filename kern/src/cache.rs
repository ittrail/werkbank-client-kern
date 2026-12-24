//! Kopien von Dateien, die auf den PCs liegen. Jede einmal geholt und behalten, solange sie sich dort nicht ändert; über der Obergrenze geht das am
//! längsten Unbenutzte zuerst.
use crate::{engine::Body, say::fail, term::lock, types::Fail};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};
use tokio::io::AsyncWriteExt;

/// So viel bleibt höchstens liegen
const LIMIT: u64 = 512 * 1024 * 1024;

pub struct Cache {
    dir: PathBuf,
    busy: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    limit: u64,
}
/// Halbfertiges verschwindet, auch wenn mittendrin abgebrochen wird
struct Part(PathBuf);
impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Cache { dir, busy: Mutex::default(), limit: LIMIT }
    }
    /// sign unterscheidet Fassungen derselben Datei, name ist der, den der Mensch sieht. Wie groß sie sein darf, entscheidet `load`
    pub async fn get(&self, key: &str, sign: &str, name: &str, load: impl Future<Output = Result<Body, Fail>>) -> Result<PathBuf, Fail> {
        let dir = self.dir.join(key).join(sign);
        let file = dir.join(safe_name(name));
        let turn = lock(&self.busy).entry(file.clone()).or_default().clone();
        let _mine = turn.lock().await;
        let done = async {
            if file.exists() {
                // Zuletzt benutzt: danach wird aufgeräumt
                let _ = fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(SystemTime::now()));
                return Ok(file.clone());
            }
            let mut from = load.await?;
            let broken = |_| fail("app.errStorage");
            fs::create_dir_all(&dir).map_err(broken)?;
            let part = Part(dir.join(format!(".teil-{}", crate::random_hex(6))));
            let mut out = tokio::fs::File::create(&part.0).await.map_err(broken)?;
            // Einen Abriss meldet die Leitung als Fehler, nie als Ende
            while let Some(d) = from.chunk().await? {
                out.write_all(&d).await.map_err(broken)?;
            }
            out.flush().await.map_err(broken)?;
            fs::rename(&part.0, &file).map_err(broken)?;
            self.tidy(&file);
            Ok(file.clone())
        }
        .await;
        lock(&self.busy).remove(&file);
        done
    }
    fn files(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                match e.metadata() {
                    Ok(m) if m.is_dir() => walk(&e.path(), out),
                    Ok(m) => out.push((e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH))),
                    Err(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, &mut out);
        out
    }
    fn tidy(&self, fresh: &Path) {
        let mut all = self.files();
        let mut sum: u64 = all.iter().map(|x| x.1).sum();
        all.sort_by_key(|x| x.2);
        for (path, size, _) in all {
            if sum <= self.limit {
                break;
            }
            if path != fresh && fs::remove_file(&path).is_ok() {
                sum -= size;
                let _ = path.parent().map(fs::remove_dir);
            }
        }
    }
    pub fn size(&self) -> u64 {
        self.files().iter().map(|x| x.1).sum()
    }
    pub fn clear(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
    pub fn forget(&self, key: &str) {
        let _ = fs::remove_dir_all(self.dir.join(key));
    }
}
/// Kurze Kennung einer Fassung
pub fn sign(parts: &[&str]) -> String {
    let mut h = ring::digest::Context::new(&ring::digest::SHA256);
    for p in parts {
        h.update(&(p.len() as u32).to_be_bytes());
        h.update(p.as_bytes());
    }
    h.finish().as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect()
}
/// Name für eine Datei auf diesem Gerät: ohne Ordner, Steuerzeichen und Zeichen, die die Endung umkehren
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let clean = clean.trim_end_matches(['.', ' ']).trim_start_matches('.');
    if clean.is_empty() {
        return "Datei".into();
    }
    if clean.len() <= 200 {
        return clean.into();
    }
    // Dateisysteme zählen Byte: vorne kürzen, die Endung behalten
    let ext = clean.rfind('.').map(|i| &clean[i..]).filter(|e| e.len() <= 13).unwrap_or_default();
    let mut end = 200 - ext.len();
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ext}", &clean[..end])
}
/// Größe einer Datei, die hochgeladen werden soll. Muss eine sein und lesbar
pub fn source_size(path: &Path) -> Result<u64, Fail> {
    let gone = |_| fail("app.errFileGone");
    let mut f = fs::File::open(path).map_err(gone)?;
    let m = f.metadata().map_err(gone)?;
    if !m.is_file() || (m.len() > 0 && f.read(&mut [0]).map_err(gone)? == 0) {
        return Err(fail("app.errFileGone"));
    }
    Ok(m.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Origin;
    fn file(n: usize) -> Result<Body, Fail> {
        Ok(Body { status: 200, mime: String::new(), length: n as u64, range: None, from: Origin::Here(vec![7; n]) })
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn keeps_and_tidies() {
        let dir = std::env::temp_dir().join(format!("wb-cache-{}", crate::random_hex(6)));
        let c = Cache { limit: 250, ..Cache::new(dir.clone()) };
        let a = c.get("k", "1", "a.txt", async { file(100) }).await.unwrap();
        assert_eq!(c.get("k", "1", "a.txt", async { panic!("zweimal geholt") }).await.unwrap(), a);
        std::thread::sleep(std::time::Duration::from_millis(20));
        c.get("k", "2", "b.txt", async { file(100) }).await.unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        c.get("k", "3", "c.txt", async { file(100) }).await.unwrap();
        assert_eq!((a.exists(), c.size()), (false, 200));
        // Misslungenes hinterlässt nichts
        assert!(c.get("k", "4", "d.txt", async { Err(fail("remote.errLost")) }).await.is_err());
        assert_eq!(c.size(), 200);
        c.clear();
        assert_eq!((c.size(), dir.exists()), (0, false));
    }
    #[test]
    fn names_stay_inside() {
        for (from, to) in [("a/b\\..\\c.txt", "c.txt"), ("..", "Datei"), ("", "Datei"), (".ssh", "ssh"), ("a:b?.png", "a_b_.png"), ("bild\u{202e}gnp.exe", "bildgnp.exe")] {
            assert_eq!(safe_name(from), to);
        }
        let long = safe_name(&format!("{}.jpeg", "ä".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with("ä.jpeg"));
    }
}
