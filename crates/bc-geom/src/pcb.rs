//! Negatyw warstwy miedzi do wypalania farby na laminacie (ADR 0015).
//!
//! Wynik to obszar, po którym może iść **środek** wiązki: płytka minus miedź
//! powiększona o promień wiązki. Dzięki temu krawędź wypalenia wypada na krawędzi
//! miedzi, a ścieżki nie robią się węższe.

use crate::ops::GeomError;
use crate::{BezPath, Point};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskOptions {
    /// Szerokość wypalanej linii (średnica wiązki), mm.
    pub beam: f64,
    /// Dodatkowy zapas farby wokół miedzi, mm (np. na podtrawianie).
    pub clearance: f64,
    /// Szerokość pasa farby usuwanego wokół miedzi, mm; `None` = całe tło.
    pub band: Option<f64>,
}

/// Miejsce, w którym odstęp między dwoma obszarami miedzi jest węższy od wiązki.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TightGap {
    /// Środek najwęższego miejsca.
    pub at: Point,
    /// Odstęp, mm.
    pub gap: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EtchMask {
    /// Obszar toru środka wiązki (kształty zamknięte z otworami).
    pub region: Vec<BezPath>,
    /// Pary obszarów miedzi, między którymi farba zostanie (możliwe zwarcia).
    pub gaps: Vec<TightGap>,
    /// Najmniejszy odstęp między obszarami miedzi, gdy jest poniżej 1 mm.
    pub min_gap: Option<f64>,
    /// Pole miedzi i pole płytki, mm².
    pub copper_area: f64,
    pub board_area: f64,
    /// Pole miedzi poza obrysem płytki, mm².
    pub outside_area: f64,
}

/// Liczy obszar wypalania. `marks` to punkty prowadzące wiertło: kształty, w których
/// farba ma zniknąć także na miedzi (docelowe otwory w farbie, nie tor wiązki).
pub fn etch_mask(
    copper: &[BezPath],
    board: &[BezPath],
    marks: &[BezPath],
    opt: &MaskOptions,
) -> Result<EtchMask, GeomError> {
    let _ = (copper, board, marks, opt);
    Err(GeomError::Invalid("negatyw PCB: brak implementacji".into()))
}

/// Płytka z linii obrysu narysowanych pisakiem o szerokości `pen` (kształty `strokes`):
/// wnętrze zamkniętych konturów, z wycięciami wewnątrz płytki.
pub fn board_from_strokes(strokes: &[BezPath], pen: f64) -> Result<Vec<BezPath>, GeomError> {
    let _ = (strokes, pen);
    Err(GeomError::Invalid("obrys PCB: brak implementacji".into()))
}

#[cfg(test)]
#[path = "pcb_tests.rs"]
mod tests;
