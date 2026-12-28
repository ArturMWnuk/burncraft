//! Wspólny stan fontów: biblioteka, ulubione, ukryte, kategorie i słowniki (ADR 0019 §3, §6).
//!
//! Zakładki współdzielą jeden [`FontsHandle`]. Ustawienia trafiają do `fonts.json` obok
//! preferencji: zmieniają się przy każdym użyciu fontu, więc nie mogą wypierać kopii
//! zapasowych `prefs.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use bc_doc::Document;
use bc_text::spell::Speller;
use bc_text::{FontSource, Library, TextError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::CmdError;

pub type FontsHandle = Arc<Mutex<Fonts>>;

const FILE: &str = "fonts.json";
const MAX_RECENT: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontPrefs {
    pub folders: Vec<String>,
    pub favorites: BTreeSet<String>,
    pub hidden: BTreeSet<String>,
    /// Rodzina → kategorie.
    pub categories: BTreeMap<String, BTreeSet<String>>,
    /// Od ostatnio użytego.
    pub recent: Vec<String>,
    pub dictionaries: Option<String>,
    pub languages: Vec<String>,
    pub words: BTreeSet<String>,
}

/// Plik fontu, którego nie dało się odczytać.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FontProblem {
    pub path: String,
    pub error: String,
}

#[derive(Default)]
pub struct Fonts {
    prefs: FontPrefs,
    /// Skąd wczytano ustawienia i dokąd je zapisać.
    dir: Option<PathBuf>,
    changed: bool,
    lib: Option<Library>,
    pub problems: Vec<FontProblem>,
    speller: Option<Arc<Speller>>,
}

pub fn text_err(e: TextError) -> CmdError {
    let code = match e {
        TextError::MissingFont(_) => "not_found",
        _ => "invalid_params",
    };
    CmdError::new(code, e.to_string())
}

/// Blokada odporna na przerwane polecenie: stan fontów jest wtedy nadal poprawny.
pub fn lock(h: &FontsHandle) -> MutexGuard<'_, Fonts> {
    h.lock().unwrap_or_else(|e| e.into_inner())
}

impl Fonts {
    pub fn prefs(&self) -> &FontPrefs {
        &self.prefs
    }

    /// Ustawienia do zmiany; zostaną zapisane po poleceniu.
    pub fn edit(&mut self) -> &mut FontPrefs {
        self.changed = true;
        &mut self.prefs
    }

    /// Wczytuje ustawienia z katalogu preferencji (raz dla danego katalogu).
    pub fn open(&mut self, dir: &Path) {
        if self.dir.as_deref() == Some(dir) {
            return;
        }
        self.dir = Some(dir.to_path_buf());
        self.prefs = std::fs::read(dir.join(FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        self.changed = false;
        self.forget();
        self.speller = None;
    }

    /// Zapisuje zmienione ustawienia.
    pub fn store(&mut self) -> std::io::Result<()> {
        let (true, Some(dir)) = (self.changed, &self.dir) else {
            return Ok(());
        };
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.prefs)?)?;
        std::fs::rename(&tmp, dir.join(FILE))?;
        self.changed = false;
        Ok(())
    }

    /// Lista folderów się zmieniła: biblioteka zostanie zbudowana od nowa.
    pub fn forget(&mut self) {
        self.lib = None;
    }

    pub fn forget_speller(&mut self) {
        self.speller = None;
    }

    fn base(&mut self) -> &Library {
        let (prefs, problems) = (&self.prefs, &mut self.problems);
        self.lib.get_or_insert_with(|| {
            problems.clear();
            let mut l = Library::with_system();
            for f in &prefs.folders {
                match l.add_dir(Path::new(f)) {
                    Ok(r) => problems.extend(r.failed.into_iter().map(|(p, error)| FontProblem {
                        path: p.to_string_lossy().into_owned(),
                        error,
                    })),
                    // np. odłączony dysk: pozostałe fonty działają
                    Err(e) => problems.push(FontProblem {
                        path: f.clone(),
                        error: e.to_string(),
                    }),
                }
            }
            l
        })
    }

    /// Fonty komputera i osadzone w dokumencie.
    pub fn library(&mut self, doc: &Document) -> Library {
        let mut l = self.base().clone();
        for (name, data) in &doc.fonts {
            // uszkodzony osadzony font to brak fontu, a nie błąd dokumentu
            let _ = l.add_data(name, data.to_vec(), FontSource::Embedded);
        }
        l
    }

    pub fn used(&mut self, family: &str) {
        if self.prefs.recent.first().is_some_and(|f| f == family) {
            return;
        }
        let r = &mut self.edit().recent;
        r.retain(|f| f != family);
        r.insert(0, family.to_string());
        r.truncate(MAX_RECENT);
    }

    pub fn speller(&mut self) -> Result<Arc<Speller>, CmdError> {
        if let Some(s) = &self.speller {
            return Ok(s.clone());
        }
        let dir = self.prefs.dictionaries.as_ref().ok_or_else(|| {
            CmdError::new(
                "invalid_state",
                "nie wskazano słownika — podaj folder z plikami .aff i .dic (text.dictionaries)",
            )
        })?;
        let s = Speller::load(Path::new(dir), &self.prefs.languages)
            .map_err(text_err)?
            .with_words(self.prefs.words.iter().cloned());
        let s = Arc::new(s);
        self.speller = Some(s.clone());
        Ok(s)
    }
}
