//! Import plików produkcyjnych Gerber RS-274X / X2 (ADR 0015, REQ-02-082).

use std::path::Path;

use bc_geom::{BezPath, Point};

use crate::{ImportOptions, Imported, IoError};

/// Strona płytki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
}

/// Odczytany plik Gerber: złożony obraz w mm (oś Y w górę).
#[derive(Debug, Clone, Default)]
pub struct Gerber {
    /// Spójne obszary obrazu: kształty zamknięte z otworami.
    pub image: Vec<BezPath>,
    /// Błyski (D03): środek i najmniejszy wymiar apertury — położenia otworów
    /// w plikach wierceń zapisanych jako Gerber.
    pub flashes: Vec<(Point, f64)>,
    /// Atrybut X2 `.FileFunction`, np. `Copper,L1,Top`.
    pub function: Option<String>,
    pub warnings: Vec<String>,
}

/// Czy dane wyglądają na plik Gerber RS-274X.
pub fn sniff(data: &[u8]) -> bool {
    let _ = data;
    false
}

/// Odczytuje plik. Błąd opisuje polecenie, którego nie da się wykonać: obraz
/// miedzi z brakami jest gorszy niż brak importu.
pub fn read(data: &[u8]) -> Result<Gerber, IoError> {
    let _ = data;
    Err(IoError::Unsupported("Gerber".into()))
}

/// Obrys płytki z pliku profilu: wnętrze zamkniętych konturów narysowanych liniami
/// (szerokość linii się nie liczy) i regiony.
pub fn board_outline(data: &[u8]) -> Result<Vec<BezPath>, IoError> {
    let _ = data;
    Err(IoError::Unsupported("Gerber".into()))
}

/// Strona płytki z atrybutu X2 albo z nazwy pliku.
pub fn side(function: Option<&str>, path: &Path) -> Option<Side> {
    let _ = (function, path);
    None
}

pub fn import(data: &[u8], opt: &ImportOptions) -> Result<Imported, IoError> {
    let _ = opt;
    read(data).map(|_| Imported::default())
}
