//! Kody kreskowe, kody 2D i znaczniki (ADR 0020): treść → moduły → kontury w mm.

mod aztec;
mod datamatrix;
mod gs1;
pub mod markers;
mod maxicode;
mod oned;
mod outline;
mod pdf417;
pub mod qr;
mod rs;

use bc_geom::BezPath;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Najwięcej znaków treści, zanim zacznie się kodowanie.
pub const MAX_DATA: usize = 8_000;
/// Największy moduł, mm.
pub const MAX_MODULE: f64 = 100.0;
/// Największa wysokość pasków, mm.
pub const MAX_HEIGHT: f64 = 1_000.0;
/// Najszersza cicha strefa, moduły.
pub const MAX_QUIET: u32 = 100;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CodeError {
    /// Treść nie nadaje się do tego kodu.
    #[error("{0}")]
    Data(String),
    /// Zły parametr.
    #[error("{0}")]
    Param(String),
}

fn data<T>(m: impl Into<String>) -> Result<T, CodeError> {
    Err(CodeError::Data(m.into()))
}

fn param<T>(m: impl Into<String>) -> Result<T, CodeError> {
    Err(CodeError::Param(m.into()))
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Symbology {
    Code128,
    Code39,
    Code93,
    Ean8,
    Ean13,
    UpcA,
    UpcE,
    Itf,
    Codabar,
    Gs1_128,
    Qr,
    DataMatrix,
    Gs1DataMatrix,
    Pdf417,
    Aztec,
    MaxiCode,
    AprilTag,
    Aruco,
}

impl Symbology {
    pub const ALL: [Symbology; 18] = [
        Symbology::Code128,
        Symbology::Code39,
        Symbology::Code93,
        Symbology::Ean8,
        Symbology::Ean13,
        Symbology::UpcA,
        Symbology::UpcE,
        Symbology::Itf,
        Symbology::Codabar,
        Symbology::Gs1_128,
        Symbology::Qr,
        Symbology::DataMatrix,
        Symbology::Gs1DataMatrix,
        Symbology::Pdf417,
        Symbology::Aztec,
        Symbology::MaxiCode,
        Symbology::AprilTag,
        Symbology::Aruco,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Symbology::Code128 => "Code 128",
            Symbology::Code39 => "Code 39",
            Symbology::Code93 => "Code 93",
            Symbology::Ean8 => "EAN-8",
            Symbology::Ean13 => "EAN-13",
            Symbology::UpcA => "UPC-A",
            Symbology::UpcE => "UPC-E",
            Symbology::Itf => "ITF",
            Symbology::Codabar => "Codabar",
            Symbology::Gs1_128 => "GS1-128",
            Symbology::Qr => "QR",
            Symbology::DataMatrix => "Data Matrix",
            Symbology::Gs1DataMatrix => "GS1 DataMatrix",
            Symbology::Pdf417 => "PDF417",
            Symbology::Aztec => "Aztec",
            Symbology::MaxiCode => "MaxiCode",
            Symbology::AprilTag => "AprilTag",
            Symbology::Aruco => "ArUco",
        }
    }

    /// Kod z samych pasków (ma wysokość).
    pub fn is_linear(self) -> bool {
        self <= Symbology::Gs1_128
    }

    /// Wymagana cicha strefa w modułach: [lewa, prawa, góra i dół].
    pub fn quiet_zone(self) -> [u32; 3] {
        match self {
            Symbology::Ean8 => [7, 7, 0],
            Symbology::Ean13 => [11, 7, 0],
            Symbology::UpcA => [9, 9, 0],
            Symbology::UpcE => [9, 7, 0],
            s if s.is_linear() => [10, 10, 0],
            Symbology::Qr => [4; 3],
            Symbology::Pdf417 => [2; 3],
            _ => [1; 3],
        }
    }

    /// Dopuszczalne wartości `correction` (pierwsza = domyślna).
    pub fn corrections(self) -> &'static [&'static str] {
        match self {
            Symbology::Qr => &["M", "L", "Q", "H"],
            Symbology::Pdf417 => &["auto", "0", "1", "2", "3", "4", "5", "6", "7", "8"],
            Symbology::Aztec => &["23", "10", "36", "50"],
            Symbology::MaxiCode => &["4", "5"],
            _ => &[],
        }
    }

    /// Dopuszczalne wartości `family` (pierwsza = domyślna).
    pub fn families(self) -> &'static [&'static str] {
        match self {
            Symbology::AprilTag => &["36h11", "36h10", "25h9", "16h5"],
            Symbology::Aruco => &["4x4", "5x5", "6x6", "7x7", "aruco"],
            _ => &[],
        }
    }

    /// Czy kod może mieć dopisaną nieobowiązkową cyfrę kontrolną.
    pub fn optional_check(self) -> bool {
        matches!(
            self,
            Symbology::Code39 | Symbology::Itf | Symbology::Codabar
        )
    }
}

/// Opis kodu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CodeSpec {
    pub symbology: Symbology,
    /// Treść; dla znaczników numer.
    pub data: String,
    /// Moduł, mm.
    #[serde(default = "d_module")]
    pub module: f64,
    /// Wysokość pasków kodu 1D, mm.
    #[serde(default = "d_height")]
    pub height: f64,
    /// Cicha strefa w modułach z każdej strony; brak = wymagana przez kod.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<u32>,
    /// Laser wypala tło zamiast ciemnych modułów.
    #[serde(default)]
    pub invert: bool,
    /// O ile mm cofa się każda krawędź wypalanego pola.
    #[serde(default)]
    pub compensation: f64,
    /// Korekcja błędów: QR L/M/Q/H, PDF417 0–8, Aztec % (5–90), MaxiCode tryb 4 albo 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<String>,
    /// PDF417: liczba kolumn danych (1–30); brak = dobrana.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// Dopisz nieobowiązkową cyfrę kontrolną (Code 39, ITF, Codabar).
    #[serde(default)]
    pub check: bool,
    /// Rodzina znaczników: 36h11, 36h10, 25h9, 16h5 albo 4x4, 5x5, 6x6, 7x7, aruco.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
}

fn d_module() -> f64 {
    0.5
}

fn d_height() -> f64 {
    15.0
}

impl CodeSpec {
    pub fn new(symbology: Symbology, data: &str) -> Self {
        CodeSpec {
            symbology,
            data: data.into(),
            module: d_module(),
            height: d_height(),
            quiet: None,
            invert: false,
            compensation: 0.0,
            correction: None,
            columns: None,
            check: false,
            family: None,
        }
    }

    /// Sprawdza parametry (bez treści).
    pub fn validate(&self) -> Result<(), CodeError> {
        let within = |v: f64, max: f64| v.is_finite() && v > 0.0 && v <= max;
        if !within(self.module, MAX_MODULE) {
            return param(format!(
                "moduł musi być większy od 0 i najwyżej {MAX_MODULE} mm"
            ));
        }
        if !within(self.height, MAX_HEIGHT) {
            return param(format!(
                "wysokość musi być większa od 0 i najwyżej {MAX_HEIGHT} mm"
            ));
        }
        if self.quiet.is_some_and(|q| q > MAX_QUIET) {
            return param(format!("cicha strefa: najwyżej {MAX_QUIET} modułów"));
        }
        let c = self.compensation;
        if !(c.is_finite() && c >= 0.0) || c > self.module * 0.499 {
            return param("kompensacja musi być od 0 do mniej niż pół modułu");
        }
        if self.columns.is_some_and(|c| !(1..=30).contains(&c)) {
            return param("liczba kolumn PDF417: 1–30");
        }
        if self.data.chars().count() > MAX_DATA {
            return data(format!("treść dłuższa niż {MAX_DATA} znaków"));
        }
        Ok(())
    }

    /// Wartość z listy dozwolonych albo domyślna.
    fn choice<'a>(
        what: &str,
        v: &'a Option<String>,
        allowed: &[&'a str],
    ) -> Result<&'a str, CodeError> {
        match v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            None => Ok(allowed.first().copied().unwrap_or("")),
            Some(v) => allowed
                .iter()
                .find(|a| a.eq_ignore_ascii_case(v))
                .copied()
                .ok_or_else(|| {
                    let mut list = allowed.to_vec();
                    list.sort_unstable();
                    CodeError::Param(format!("{what} {v}: dostępne {}", list.join(", ")))
                }),
        }
    }
}

/// Macierz modułów; wiersz 0 na górze, `true` = ciemny.
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    pub width: usize,
    pub height: usize,
    cells: Vec<bool>,
}

impl Matrix {
    fn new(width: usize, height: usize) -> Self {
        Matrix {
            width,
            height,
            cells: vec![false; width * height],
        }
    }

    pub fn get(&self, x: usize, y: usize) -> bool {
        self.cells[y * self.width + x]
    }

    fn set(&mut self, x: usize, y: usize, v: bool) {
        self.cells[y * self.width + x] = v;
    }
}

/// Kod przed przeliczeniem na mm.
enum Symbol {
    /// Szerokości na przemian: pasek, przerwa, pasek… (moduły).
    Bars(Vec<f64>),
    /// Kwadratowe moduły albo prostokątne o podanej wysokości (PDF417).
    Cells(Matrix, f64),
    /// Wiersze sześciokątów MaxiCode.
    Hexagons(Matrix),
}

/// Gotowy kod.
#[derive(Debug, Clone)]
pub struct Laid {
    /// Zamknięte kontury wypalanego pola; (0, 0) = lewy dolny róg z cichą strefą.
    pub path: BezPath,
    /// Rozmiar z cichą strefą, mm.
    pub size: [f64; 2],
    /// Moduły bez cichej strefy: szerokość i wysokość.
    pub modules: [u32; 2],
    /// Zakodowana treść z cyframi kontrolnymi.
    pub text: String,
}

/// Koduje treść i liczy kontury.
pub fn layout(spec: &CodeSpec) -> Result<Laid, CodeError> {
    spec.validate()?;
    if spec.data.is_empty() {
        return data("treść kodu jest pusta");
    }
    let s = spec.symbology;
    let level = match (s, &spec.correction) {
        // dowolny procent, nie tylko z listy podpowiedzi
        (Symbology::Aztec, Some(v)) => v.trim(),
        _ => CodeSpec::choice("korekcja błędów", &spec.correction, s.corrections())?,
    };
    let family = CodeSpec::choice("rodzina znaczników", &spec.family, s.families())?;
    let d = spec.data.as_str();
    let (symbol, text) = match s {
        Symbology::Code128 => (oned::code128(d)?, d.to_string()),
        Symbology::Gs1_128 => {
            let g = gs1::parse(d)?;
            (oned::gs1_128(&g)?, d.to_string())
        }
        Symbology::Code39 => oned::code39(d, spec.check)?,
        Symbology::Code93 => (oned::code93(d)?, d.to_string()),
        Symbology::Ean8 => oned::ean8(d)?,
        Symbology::Ean13 => oned::ean13(d)?,
        Symbology::UpcA => oned::upc_a(d)?,
        Symbology::UpcE => oned::upc_e(d)?,
        Symbology::Itf => oned::itf(d, spec.check)?,
        Symbology::Codabar => oned::codabar(d, spec.check)?,
        Symbology::Qr => (
            Symbol::Cells(qr::encode(d.as_bytes(), level)?, 1.0),
            d.into(),
        ),
        Symbology::DataMatrix => (Symbol::Cells(datamatrix::encode(d)?, 1.0), d.into()),
        Symbology::Gs1DataMatrix => {
            let g = gs1::parse(d)?;
            (Symbol::Cells(datamatrix::encode_gs1(&g)?, 1.0), d.into())
        }
        Symbology::Pdf417 => {
            let m = pdf417::encode(d, level, spec.columns)?;
            (Symbol::Cells(m, pdf417::ROW_HEIGHT), d.into())
        }
        Symbology::Aztec => (Symbol::Cells(aztec::encode(d, level)?, 1.0), d.into()),
        Symbology::MaxiCode => (Symbol::Hexagons(maxicode::encode(d, level)?), d.into()),
        Symbology::AprilTag | Symbology::Aruco => (
            Symbol::Cells(markers::encode(family, d)?, 1.0),
            d.trim().into(),
        ),
    };
    let quiet = spec.quiet.map_or(s.quiet_zone(), |q| {
        [q, q, if s.is_linear() { 0 } else { q }]
    });
    outline::lay(spec, symbol, quiet, text)
}

/// Treść jako bajty: ASCII bez zmian albo UTF-8 z oznaczeniem ECI 26.
fn needs_eci(d: &str) -> bool {
    !d.is_ascii()
}
