//! Was auf dem Gerät bleibt: verschlüsselt mit einem Schlüssel aus dem Sicherheitsspeicher, geschrieben in einem Zug.
//!
//! Aufbau einer Datei: `WBK1`, 12 Byte Nonce, AES-256-GCM. Mitgeprüft wird der Name der Datei: Vertauschte Dateien fallen auf.
use std::{fs, io::{self, Write}, path::{Path, PathBuf}};

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};

use crate::ident::random;

const MAGIC: &[u8; 4] = b"WBK1";
pub(crate) struct Store { dir: PathBuf, key: LessSafeKey }
impl Store {
    pub fn new(dir: &Path, key: &[u8; 32]) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let key = UnboundKey::new(&AES_256_GCM, key).map_err(|_| io::ErrorKind::InvalidInput)?;
        Ok(Self { dir: dir.to_owned(), key: LessSafeKey::new(key) })
    }
    fn aad(name: &str) -> Aad<Vec<u8>> { Aad::from([b"werkbank-client-1\0", name.as_bytes()].concat()) }
    /// None: gibt es nicht oder ist nicht zu entschlüsseln. Unlesbares wird zur Seite gelegt statt überschrieben: Vielleicht braucht es noch jemand
    pub fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let path = self.dir.join(name);
        let mut data = match fs::read(&path) { Ok(d) => d, Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(e) };
        if let Some(n) = data.strip_prefix(MAGIC).and_then(|d| d.first_chunk::<12>()).copied()
            && let Ok(plain) = self.key.open_in_place(Nonce::assume_unique_for_key(n), Self::aad(name), &mut data[16..]) { return Ok(Some(plain.to_vec())); }
        self.aside(name)?;
        Ok(None)
    }
    pub fn aside(&self, name: &str) -> io::Result<()> { fs::rename(self.dir.join(name), self.dir.join(format!("{name}.defekt-{}", crate::client::now_ms()))) }
    /// Entweder steht danach das Neue da oder noch das Alte, nie etwas Halbes
    pub fn write(&self, name: &str, plain: &[u8]) -> io::Result<()> {
        let nonce = random::<12>();
        let mut data = plain.to_vec();
        self.key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Self::aad(name), &mut data).map_err(|_| io::ErrorKind::InvalidData)?;
        let (path, tmp) = (self.dir.join(name), self.dir.join(format!("{name}.neu")));
        let mut o = fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut file = o.open(&tmp)?;
        file.write_all(MAGIC)?;
        file.write_all(&nonce)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &path)?;
        // Auch der Name muss einen Stromausfall überstehen. Windows kennt das nicht für Ordner
        #[cfg(unix)]
        fs::File::open(&self.dir)?.sync_all()?;
        Ok(())
    }
    pub fn remove(&self, name: &str) { let _ = fs::remove_file(self.dir.join(name)); }
}
