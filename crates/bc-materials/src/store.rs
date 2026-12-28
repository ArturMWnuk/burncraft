//! Plik biblioteki i zdjęcia w katalogu preferencji (ADR 0016 §2).

use std::collections::BTreeMap;
use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::library::{valid_photo_name, Library, LIBRARY_SCHEMA};
use crate::Entry;

/// Największe zdjęcie.
pub const MAX_PHOTO: usize = 8 * 1024 * 1024;

pub struct Store {
    dir: PathBuf,
}

/// Plik JSON eksportu: biblioteka i zdjęcia (base64).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Exchange {
    schema: u32,
    entries: Vec<Entry>,
    #[serde(default)]
    photos: BTreeMap<String, String>,
}

/// Losowy identyfikator wpisu.
pub fn new_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("źródło losowości systemu");
    format!("m{:016x}", u64::from_be_bytes(b))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Nazwa zdjęcia ze skrótu treści; błąd, gdy to nie PNG/JPEG albo za duże.
fn photo_name(data: &[u8]) -> Result<String, String> {
    if data.len() > MAX_PHOTO {
        return Err("zdjęcie: najwyżej 8 MB".into());
    }
    let ext = match bc_doc::note_image_mime(data) {
        Some("image/png") => "png",
        Some(_) => "jpg",
        None => return Err("zdjęcie: tylko PNG albo JPEG".into()),
    };
    let hash = Sha256::digest(data);
    let hex: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{hex}.{ext}"))
}

impl Store {
    /// `dir` — katalog preferencji.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Store { dir: dir.into() }
    }

    pub(crate) fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    fn file(&self) -> PathBuf {
        self.dir.join("materials.json")
    }

    fn photo_file(&self, name: &str) -> PathBuf {
        self.dir.join("material-photos").join(name)
    }

    pub fn load(&self) -> Result<Library, String> {
        let f = self.file();
        let b = match std::fs::read(&f) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Library::default()),
            Err(e) => return Err(format!("{}: {e}", f.display())),
        };
        let mut l: Library =
            serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", f.display()))?;
        if l.schema > LIBRARY_SCHEMA {
            return Err(format!(
                "{}: plik z nowszej wersji programu (schemat {})",
                f.display(),
                l.schema
            ));
        }
        l.sort();
        Ok(l)
    }

    /// Zapis przez plik tymczasowy; poprzednia wersja zostaje jako `.bak`. Usuwa
    /// zdjęcia, których żaden wpis już nie używa.
    pub fn save(&self, lib: &Library, before: &Library) -> Result<(), String> {
        let f = self.file();
        let err = |e: std::io::Error| format!("{}: {e}", f.display());
        std::fs::create_dir_all(&self.dir).map_err(err)?;
        let tmp = self.dir.join("materials.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(lib).unwrap_or_default()).map_err(err)?;
        if f.exists() {
            std::fs::copy(&f, self.dir.join("materials.json.bak")).map_err(err)?;
        }
        std::fs::rename(&tmp, &f).map_err(err)?;
        let used = lib.photo_uses();
        for p in before.photo_uses().keys() {
            if !used.contains_key(p) {
                let _ = std::fs::remove_file(self.photo_file(p));
            }
        }
        Ok(())
    }

    pub fn add_photo(&self, data: &[u8]) -> Result<String, String> {
        let name = photo_name(data)?;
        let f = self.photo_file(&name);
        if !f.exists() {
            let err = |e: std::io::Error| format!("{}: {e}", f.display());
            std::fs::create_dir_all(self.dir.join("material-photos")).map_err(err)?;
            std::fs::write(&f, data).map_err(err)?;
        }
        Ok(name)
    }

    pub fn photo(&self, name: &str) -> Result<Vec<u8>, String> {
        if !valid_photo_name(name) {
            return Err(format!("zła nazwa zdjęcia {name}"));
        }
        std::fs::read(self.photo_file(name)).map_err(|e| format!("zdjęcie {name}: {e}"))
    }

    /// Treść pliku JSON (REQ-07-091) ze zdjęciami.
    pub fn export_json(&self, entries: Vec<Entry>) -> Result<Vec<u8>, String> {
        let mut photos = BTreeMap::new();
        for n in entries.iter().flat_map(|e| &e.photos) {
            if !photos.contains_key(n) {
                photos.insert(n.clone(), STANDARD.encode(self.photo(n)?));
            }
        }
        serde_json::to_vec_pretty(&Exchange {
            schema: LIBRARY_SCHEMA,
            entries,
            photos,
        })
        .map_err(|e| e.to_string())
    }
}

/// Zdjęcia z pliku: nazwa → treść (jeszcze niezapisane w bibliotece).
pub type Photos = BTreeMap<String, Vec<u8>>;

/// Odczyt pliku JSON: sprawdzone wpisy, zdjęcia i uwagi.
pub fn read_json(bytes: &[u8]) -> Result<(Vec<Entry>, Photos, Vec<String>), String> {
    let x: Exchange = serde_json::from_slice(bytes).map_err(|e| format!("JSON: {e}"))?;
    if x.schema > LIBRARY_SCHEMA {
        return Err(format!(
            "plik z nowszej wersji programu (schemat {})",
            x.schema
        ));
    }
    let mut photos = Photos::new();
    for (n, b64) in x.photos {
        let data = STANDARD
            .decode(b64)
            .map_err(|e| format!("zdjęcie {n}: {e}"))?;
        // nazwa liczona z treści: plik nie wskaże cudzej ścieżki ani nie podmieni zdjęcia
        if photo_name(&data)? != n {
            return Err(format!("zdjęcie {n}: nazwa nie zgadza się z treścią"));
        }
        photos.insert(n, data);
    }
    let mut entries = x.entries;
    for (i, e) in entries.iter_mut().enumerate() {
        e.normalize().map_err(|m| format!("wpis {}: {m}", i + 1))?;
    }
    Ok((entries, photos, Vec::new()))
}
