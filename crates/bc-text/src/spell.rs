//! Pisownia ze słownikami Hunspell wskazanymi przez użytkownika (REQ-05-025, ADR 0019 §6).

use std::collections::BTreeSet;
use std::path::Path;

use crate::TextError;

/// Największy plik słownika.
const MAX_BYTES: u64 = 64 << 20;
const MAX_ERRORS: usize = 500;
const MAX_SUGGESTIONS: usize = 6;

/// Nieznane słowo; pozycje w znakach.
#[derive(Debug, Clone, PartialEq)]
pub struct Misspelling {
    pub word: String,
    pub start: usize,
    pub end: usize,
    pub suggestions: Vec<String>,
}

pub struct Speller {
    dicts: Vec<spellbook::Dictionary>,
    /// Słowa dodane przez użytkownika (małe litery).
    own: BTreeSet<String>,
}

fn err(m: impl std::fmt::Display) -> TextError {
    TextError::Dictionary(m.to_string())
}

/// Tekst w UTF-8 albo w kodowaniu z wiersza `SET` (ISO 8859-2 i CP1250 w starszych słownikach).
fn decode(data: Vec<u8>, set: &str) -> Result<String, TextError> {
    if set.is_empty() || set.eq_ignore_ascii_case("UTF-8") {
        return String::from_utf8(data).map_err(|_| err("słownik nie jest w UTF-8"));
    }
    if data.is_ascii() {
        return Ok(data.into_iter().map(char::from).collect());
    }
    let s = set.to_ascii_uppercase().replace(['-', '_'], "");
    let table: &str = match s.as_str() {
        "ISO88591" | "ISO885915" | "MICROSOFTCP1252" => return Ok(data.into_iter().map(char::from).collect()),
        "ISO88592" => "\u{a0}Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{ad}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙",
        _ => {
            return Err(err(format!(
                "kodowanie {set} nie jest obsługiwane; użyj słownika w UTF-8"
            )))
        }
    };
    let table: Vec<char> = table.chars().collect();
    Ok(data
        .into_iter()
        .map(|b| match b {
            0xA0.. => table[usize::from(b - 0xA0)],
            _ => char::from(b),
        })
        .collect())
}

fn read(p: &Path) -> Result<Vec<u8>, TextError> {
    let io = |e: std::io::Error| err(format!("{}: {e}", p.display()));
    if std::fs::metadata(p).map_err(io)?.len() > MAX_BYTES {
        return Err(err(format!("{}: plik jest za duży", p.display())));
    }
    std::fs::read(p).map_err(io)
}

impl std::fmt::Debug for Speller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Speller({} słowników)", self.dicts.len())
    }
}

impl Speller {
    /// Języki w folderze: nazwy, które mają i `.aff`, i `.dic`.
    pub fn languages(dir: &Path) -> Result<Vec<String>, TextError> {
        let list = std::fs::read_dir(dir).map_err(|e| err(format!("{}: {e}", dir.display())))?;
        let names: BTreeSet<String> = list
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        Ok(names
            .iter()
            .filter_map(|n| n.strip_suffix(".dic"))
            .filter(|n| names.contains(&format!("{n}.aff")))
            .map(str::to_string)
            .collect())
    }

    pub fn load(dir: &Path, languages: &[String]) -> Result<Speller, TextError> {
        if languages.is_empty() {
            return Err(err("nie wybrano języka słownika"));
        }
        let have = Self::languages(dir)?;
        let mut dicts = Vec::new();
        for l in languages {
            // nazwa musi pochodzić z listy, więc nie wskaże pliku spoza folderu
            if !have.contains(l) {
                return Err(err(format!("brak słownika {l} w {}", dir.display())));
            }
            let aff = read(&dir.join(format!("{l}.aff")))?;
            let set = String::from_utf8_lossy(&aff)
                .lines()
                .find_map(|s| s.trim_start_matches('\u{feff}').strip_prefix("SET "))
                .unwrap_or("")
                .trim()
                .to_string();
            let aff = decode(aff, &set)?;
            let dic = decode(read(&dir.join(format!("{l}.dic")))?, &set)?;
            let d = spellbook::Dictionary::new(&aff, &dic).map_err(|e| err(format!("{l}: {e}")))?;
            dicts.push(d);
        }
        Ok(Speller {
            dicts,
            own: BTreeSet::new(),
        })
    }

    pub fn with_words(mut self, words: impl IntoIterator<Item = String>) -> Speller {
        self.own = words.into_iter().map(|w| w.to_lowercase()).collect();
        self
    }

    fn known(&self, w: &str) -> bool {
        self.own.contains(&w.to_lowercase()) || self.dicts.iter().any(|d| d.check(w))
    }

    /// Słowa, których nie zna żaden z wybranych słowników.
    pub fn check(&self, text: &str) -> Vec<Misspelling> {
        let c: Vec<char> = text.chars().collect();
        let part = |i: usize| {
            c[i].is_alphabetic()
                || (matches!(c[i], '\'' | '’' | '-')
                    && i > 0
                    && c[i - 1].is_alphabetic()
                    && c.get(i + 1).is_some_and(|n| n.is_alphabetic()))
        };
        let mut out = Vec::new();
        let mut i = 0;
        while i < c.len() && out.len() < MAX_ERRORS {
            if !c[i].is_alphanumeric() {
                i += 1;
                continue;
            }
            let start = i;
            let mut digits = false;
            while i < c.len() && (c[i].is_alphanumeric() || part(i)) {
                digits |= c[i].is_numeric();
                i += 1;
            }
            let word: String = c[start..i].iter().collect();
            if digits || self.known(&word) {
                continue;
            }
            let mut suggestions = Vec::new();
            for d in &self.dicts {
                let mut s = Vec::new();
                d.suggest(&word, &mut s);
                suggestions.extend(s);
            }
            let mut seen = BTreeSet::new();
            suggestions.retain(|s| seen.insert(s.clone()));
            suggestions.truncate(MAX_SUGGESTIONS);
            out.push(Misspelling {
                word,
                start,
                end: i,
                suggestions,
            });
        }
        out
    }
}
