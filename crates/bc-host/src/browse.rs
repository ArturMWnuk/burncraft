//! Foldery i pliki dla okna plików GUI (`gui.browse`: Otwórz, Importuj, Zapisz jako).
//!
//! To metoda kanału okna, nie polecenie rejestru: agent MCP nie dostaje wglądu
//! w dysk użytkownika. Sam plik otwiera i zapisuje polecenie rejestru
//! (`file.open`, `file.save`, …) z pełną ścieżką wybraną w oknie.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

/// Najwięcej pozycji w jednej odpowiedzi (folder z tysiącami plików nie blokuje okna).
const MAX_ENTRIES: usize = 2000;

/// Katalog domowy użytkownika.
fn home() -> Option<PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

fn show(p: &Path) -> String {
    // canonicalize() na Windows dodaje przedrostek \\?\, którego użytkownik nie zna
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\UNC\")
        .map(|r| format!(r"\\{r}"))
        .or_else(|| s.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or(s)
}

/// Skróty do miejsc: katalogi użytkownika i dyski. `id` tłumaczy okno.
fn places() -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(h) = home() {
        out.push(json!({"id": "home", "path": show(&h)}));
        for (id, name) in [
            ("desktop", "Desktop"),
            ("documents", "Documents"),
            ("downloads", "Downloads"),
        ] {
            let p = h.join(name);
            if p.is_dir() {
                out.push(json!({"id": id, "path": show(&p)}));
            }
        }
    }
    if cfg!(windows) {
        for l in b'C'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", l as char));
            if p.is_dir() {
                out.push(json!({"id": "drive", "path": show(&p)}));
            }
        }
    } else {
        out.push(json!({"id": "drive", "path": "/"}));
    }
    out
}

#[cfg(windows)]
fn hidden(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM
    m.file_attributes() & 0x6 != 0
}

#[cfg(not(windows))]
fn hidden(_: &std::fs::Metadata) -> bool {
    false
}

/// Zawartość folderu `dir` (plik → jego folder; brak → `fallback` albo katalog
/// użytkownika). `ext` ogranicza pliki do rozszerzeń (bez kropki, małymi literami).
pub fn list(dir: Option<&str>, ext: &[String], fallback: Option<PathBuf>) -> Result<Value, String> {
    let asked = match dir.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => fallback
            .filter(|p| p.is_dir())
            .or_else(|| home().map(|h| h.join("Documents")).filter(|p| p.is_dir()))
            .or_else(home)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    let abs = asked
        .canonicalize()
        .map_err(|e| format!("{}: {e}", asked.display()))?;
    let abs = if abs.is_file() {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    } else {
        abs
    };
    let abs = PathBuf::from(show(&abs));
    let read = std::fs::read_dir(&abs).map_err(|e| format!("{}: {e}", abs.display()))?;
    let mut items: Vec<(bool, String, u64, u64)> = Vec::new();
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // metadata() podąża za dowiązaniami; niedostępne pozycje pomijamy
        let Ok(m) = std::fs::metadata(e.path()) else {
            continue;
        };
        if name.starts_with('.') || hidden(&m) {
            continue;
        }
        let is_dir = m.is_dir();
        if !is_dir && !ext.is_empty() {
            let x = Path::new(&name)
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase());
            if !x.is_some_and(|x| ext.contains(&x)) {
                continue;
            }
        }
        let modified = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        items.push((is_dir, name, if is_dir { 0 } else { m.len() }, modified));
    }
    items.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    let truncated = items.len() > MAX_ENTRIES;
    items.truncate(MAX_ENTRIES);
    let entries: Vec<Value> = items
        .into_iter()
        .map(|(is_dir, name, size, modified)| {
            json!({"path": show(&abs.join(&name)), "name": name, "dir": is_dir, "size": size, "modified": modified})
        })
        .collect();
    Ok(json!({
        "dir": show(&abs),
        "parent": abs.parent().map(show),
        "places": places(),
        "entries": entries,
        "truncated": truncated,
    }))
}
