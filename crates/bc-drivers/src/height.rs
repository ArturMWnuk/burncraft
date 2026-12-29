//! Mapa wysokości powierzchni (ADR 0024 §5, REQ-11-031): siatka punktów z sondy i poprawka Z.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Największa liczba punktów siatki.
pub const MAX_POINTS: usize = 2500;

/// Prostokątna siatka wysokości we współrzędnych roboczych maszyny, mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeightMap {
    /// Obszar [x0, y0, x1, y1].
    pub area: [f64; 4],
    pub cols: usize,
    pub rows: usize,
    /// Z zetknięcia, wierszami od y0; w wierszu od x0.
    pub z: Vec<f64>,
    /// Punkt, nad którym ustawiono ostrość.
    pub reference: [f64; 2],
    /// Z głowicy przy ustawionej ostrości.
    pub focus: f64,
}

impl HeightMap {
    pub fn validate(&self) -> Result<(), String> {
        let [x0, y0, x1, y1] = self.area;
        if !(self.area.iter().all(|v| v.is_finite()) && x1 - x0 >= 1.0 && y1 - y0 >= 1.0) {
            return Err("area: x0 < x1, y0 < y1, co najmniej 1 mm".into());
        }
        if self.cols < 2 || self.rows < 2 || self.cols.saturating_mul(self.rows) > MAX_POINTS {
            return Err(format!(
                "cols, rows: co najmniej 2, razem do {MAX_POINTS} punktów"
            ));
        }
        if self.z.len() != self.cols * self.rows {
            return Err(format!(
                "z: {} wartości zamiast {}",
                self.z.len(),
                self.cols * self.rows
            ));
        }
        if !(self.z.iter().all(|v| v.is_finite())
            && self.focus.is_finite()
            && self.reference.iter().all(|v| v.is_finite()))
        {
            return Err("z, focus, reference: liczby skończone".into());
        }
        Ok(())
    }

    /// Punkt siatki (kolumna, wiersz).
    pub fn point(&self, c: usize, r: usize) -> [f64; 2] {
        let [x0, y0, x1, y1] = self.area;
        [
            x0 + (x1 - x0) * c as f64 / (self.cols - 1) as f64,
            y0 + (y1 - y0) * r as f64 / (self.rows - 1) as f64,
        ]
    }

    /// Wysokość powierzchni; poza siatką jak na jej brzegu.
    pub fn height(&self, x: f64, y: f64) -> f64 {
        let [x0, y0, x1, y1] = self.area;
        let cell = |v: f64, a: f64, b: f64, n: usize| {
            let t = ((v - a) / (b - a)).clamp(0.0, 1.0) * (n - 1) as f64;
            let i = (t.floor() as usize).min(n - 2);
            (i, t - i as f64)
        };
        let (c, u) = cell(x, x0, x1, self.cols);
        let (r, v) = cell(y, y0, y1, self.rows);
        let z = |c: usize, r: usize| self.z[r * self.cols + c];
        let low = z(c, r) * (1.0 - u) + z(c + 1, r) * u;
        let high = z(c, r + 1) * (1.0 - u) + z(c + 1, r + 1) * u;
        low * (1.0 - v) + high * v
    }

    /// Z głowicy, przy którym powierzchnia w (x, y) jest ostra.
    pub fn focus_at(&self, x: f64, y: f64) -> f64 {
        self.focus + self.height(x, y) - self.height(self.reference[0], self.reference[1])
    }

    /// Najdłuższy ruch ze stałym nachyleniem Z, mm.
    pub fn step(&self) -> f64 {
        let [x0, y0, x1, y1] = self.area;
        let cell = ((x1 - x0) / (self.cols - 1) as f64).min((y1 - y0) / (self.rows - 1) as f64);
        (cell / 4.0).clamp(0.5, 10.0)
    }

    pub fn contains(&self, b: [f64; 4]) -> bool {
        let e = 0.01;
        b[0] >= self.area[0] - e
            && b[1] >= self.area[1] - e
            && b[2] <= self.area[2] + e
            && b[3] <= self.area[3] + e
    }
}
