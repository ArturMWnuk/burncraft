//! Font zapisany jako gotowe kreski: Hershey, SHX i SVG-font mają wspólną postać.

use std::collections::HashMap;

use bc_geom::BezPath;

/// Znak: odstęp do następnego i kontury (zwykle otwarte), linia bazowa w y = 0.
#[derive(Debug, Clone, Default)]
pub struct Glyph {
    pub advance: f64,
    pub strokes: Vec<BezPath>,
}

#[derive(Debug, Clone, Default)]
pub struct StrokeFont {
    pub family: String,
    /// Wysokość wielkiej litery w jednostkach fontu.
    pub cap: f64,
    /// Odstęp wierszy w jednostkach fontu.
    pub line: f64,
    pub glyphs: HashMap<char, Glyph>,
    /// Zmniejszenie odstępu między parą znaków.
    pub kern: HashMap<(char, char), f64>,
    /// Kontury zamknięte (SVG-font z obrysami), a nie kreski.
    pub outline: bool,
}

impl StrokeFont {
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs.get(&c)
    }
}
