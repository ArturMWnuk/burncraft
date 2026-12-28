//! Opis obiektu tekstu (ADR 0019 §2). Kontury liter liczy `bc-text`; dokument trzyma
//! opis razem z gotowym wynikiem, więc nie potrzebuje fontów.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Document, Kind, ObjectId};

/// Najwyżej tyle znaków w jednym obiekcie.
pub const MAX_CHARS: usize = 100_000;
/// Największa wysokość litery, mm.
pub const MAX_SIZE: f64 = 10_000.0;
/// Największy osadzony plik fontu.
pub const MAX_FONT_BYTES: u64 = 64 << 20;

/// Font wskazany nazwą rodziny i stylem.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct FontRef {
    pub family: String,
    #[serde(default = "regular")]
    pub style: String,
}

fn regular() -> String {
    "Regular".into()
}

impl FontRef {
    pub fn new(family: &str, style: &str) -> Self {
        FontRef {
            family: family.into(),
            style: style.into(),
        }
    }
}

/// Wbudowany font jednokreskowy: jest zawsze i na każdym komputerze.
impl Default for FontRef {
    fn default() -> Self {
        FontRef::new("Hershey Sans", "Regular")
    }
}

impl std::fmt::Display for FontRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.family, self.style)
    }
}

/// Fragment tekstu w jednym stylu; `\n` zaczyna wiersz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    pub text: String,
    #[serde(default)]
    pub font: FontRef,
    /// Wysokość wielkiej litery, mm.
    #[serde(default = "d_size")]
    pub size: f64,
    #[serde(default = "yes")]
    pub kerning: bool,
    #[serde(default = "yes")]
    pub ligatures: bool,
    /// Cechy OpenType, np. `ss01`, `salt=2`, `-calt`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

fn d_size() -> f64 {
    10.0
}

fn yes() -> bool {
    true
}

fn one() -> f64 {
    1.0
}

impl Default for Run {
    fn default() -> Self {
        Run {
            text: String::new(),
            font: FontRef::default(),
            size: d_size(),
            kerning: true,
            ligatures: true,
            features: Vec::new(),
        }
    }
}

impl Run {
    /// Czy fragmenty różnią się tylko treścią.
    pub fn same_style(&self, o: &Run) -> bool {
        self.font == o.font
            && self.size == o.size
            && self.kerning == o.kerning
            && self.ligatures == o.ligatures
            && self.features == o.features
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    /// Do obu stron ramki; poza ramką jak `left`.
    Justify,
}

/// Gdzie układany jest tekst.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Flow {
    /// Od punktu: linia bazowa pierwszego wiersza w (0, 0).
    #[default]
    Point,
    /// W ramce z lewym górnym rogiem w (0, 0); długie wiersze są zawijane.
    Frame { w: f64, h: f64 },
    /// Wzdłuż ścieżki obiektu.
    Path {
        object: ObjectId,
        /// Odstęp od początku ścieżki, mm.
        #[serde(default)]
        offset: f64,
        /// Po drugiej stronie ścieżki, czytany w przeciwnym kierunku.
        #[serde(default)]
        flip: bool,
    },
}

/// Wypaczenie: tekst wypełnia zamknięty kształt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Warp {
    /// Kontur w składni SVG, w układzie tekstu.
    pub shape: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextSpec {
    pub runs: Vec<Run>,
    #[serde(default)]
    pub align: Align,
    /// Dodatkowy odstęp między literami, mm.
    #[serde(default)]
    pub letter_spacing: f64,
    /// Odstęp wierszy jako krotność odstępu z fontu.
    #[serde(default = "one")]
    pub line_spacing: f64,
    /// Litery jedna pod drugą, kolumny od prawej do lewej.
    #[serde(default)]
    pub vertical: bool,
    #[serde(default)]
    pub flow: Flow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<Warp>,
    /// Połącz zachodzące na siebie litery w jeden kontur.
    #[serde(default)]
    pub weld: bool,
}

impl Default for TextSpec {
    fn default() -> Self {
        TextSpec {
            runs: vec![Run::default()],
            align: Align::Left,
            letter_spacing: 0.0,
            line_spacing: 1.0,
            vertical: false,
            flow: Flow::Point,
            warp: None,
            weld: false,
        }
    }
}

impl TextSpec {
    /// Sama treść.
    pub fn plain(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    /// Usuwa puste fragmenty i łączy sąsiednie w tym samym stylu. Zostaje co najmniej jeden.
    pub fn tidy(&mut self) {
        let mut out: Vec<Run> = Vec::new();
        let first = self.runs.first().cloned().unwrap_or_default();
        for r in self.runs.drain(..) {
            match out.last_mut() {
                _ if r.text.is_empty() => {}
                Some(l) if l.same_style(&r) => l.text.push_str(&r.text),
                _ => out.push(r),
            }
        }
        if out.is_empty() {
            out.push(first);
        }
        self.runs = out;
    }

    /// Dzieli fragmenty na granicy znaku `at`; zwraca numer fragmentu, który się tam zaczyna.
    fn split(&mut self, at: usize) -> usize {
        let mut pos = 0;
        for i in 0..self.runs.len() {
            let n = self.runs[i].text.chars().count();
            if at == pos {
                return i;
            }
            if at < pos + n {
                let r = &mut self.runs[i];
                let byte = r
                    .text
                    .char_indices()
                    .nth(at - pos)
                    .map_or(r.text.len(), |(b, _)| b);
                let mut tail = r.clone();
                tail.text = r.text.split_off(byte);
                self.runs.insert(i + 1, tail);
                return i + 1;
            }
            pos += n;
        }
        self.runs.len()
    }

    /// Fragmenty znaków `from..to` z ich stylami.
    pub fn slice(&self, from: usize, to: usize) -> Vec<Run> {
        let mut t = self.clone();
        let a = t.split(from);
        let b = t.split(to);
        t.runs[a..b].to_vec()
    }

    /// Zmienia styl znaków `from..to`.
    pub fn restyle(&mut self, from: usize, to: usize, f: impl Fn(&mut Run)) {
        let a = self.split(from);
        let b = self.split(to);
        self.runs[a..b].iter_mut().for_each(f);
        self.tidy();
    }

    /// Podmienia treść; litery, które zostały na początku i końcu, zachowują styl,
    /// a wstawione biorą styl litery przed nimi.
    pub fn set_text(&mut self, text: &str) {
        let old: Vec<char> = self.plain().chars().collect();
        let new: Vec<char> = text.chars().collect();
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let tail = old[head..]
            .iter()
            .rev()
            .zip(new[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let style = {
            let mut pos = 0;
            let want = head.saturating_sub(1);
            self.runs
                .iter()
                .find(|r| {
                    pos += r.text.chars().count();
                    want < pos
                })
                .or(self.runs.last())
                .cloned()
                .unwrap_or_default()
        };
        let a = self.split(head);
        let b = self.split(old.len() - tail);
        let mid = Run {
            text: new[head..new.len() - tail].iter().collect(),
            ..style
        };
        self.runs.splice(a..b, [mid]);
        self.tidy();
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.runs.is_empty() {
            return Err("brak fragmentów".into());
        }
        if self
            .runs
            .iter()
            .map(|r| r.text.chars().count())
            .sum::<usize>()
            > MAX_CHARS
        {
            return Err(format!("tekst: najwyżej {MAX_CHARS} znaków"));
        }
        for r in &self.runs {
            if !(r.size > 0.0 && r.size <= MAX_SIZE) {
                return Err(format!("size: wysokość liter od 0 do {MAX_SIZE} mm"));
            }
            if r.features.len() > 64 {
                return Err("features: najwyżej 64 cechy".into());
            }
        }
        if !self.letter_spacing.is_finite() || self.letter_spacing.abs() > MAX_SIZE {
            return Err("letter_spacing: liczba w mm".into());
        }
        if !(self.line_spacing > 0.0 && self.line_spacing <= 100.0) {
            return Err("line_spacing: krotność od 0 do 100".into());
        }
        match self.flow {
            Flow::Frame { w, h } if !(w > 0.0 && h > 0.0 && w <= 1e5 && h <= 1e5) => {
                Err("ramka: szerokość i wysokość muszą być większe od 0".into())
            }
            Flow::Path { offset, .. } if !offset.is_finite() || offset.abs() > 1e6 => {
                Err("offset: liczba w mm".into())
            }
            _ => Ok(()),
        }
    }
}

/// Nazwa osadzonego fontu: skrót treści i rozszerzenie.
pub fn font_name(data: &[u8]) -> String {
    let ext = match data {
        [b'O', b'T', b'T', b'O', ..] => "otf",
        [b't', b't', b'c', b'f', ..] => "ttc",
        [0, 1, 0, 0, ..] | [b't', b'r', b'u', b'e', ..] => "ttf",
        d if d.starts_with(b"AutoCAD-86") => "shx",
        _ => "svg",
    };
    let hash: String = Sha256::digest(data)
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{hash}.{ext}")
}

impl Document {
    /// Opisy wszystkich tekstów z ich identyfikatorami.
    pub fn texts(&self) -> Vec<(ObjectId, &TextSpec)> {
        self.all_objects()
            .into_iter()
            .filter_map(|o| match &o.kind {
                Kind::Text { spec, .. } => Some((o.id, &**spec)),
                _ => None,
            })
            .collect()
    }

    /// Fonty użyte w tekstach, bez powtórzeń.
    pub fn used_fonts(&self) -> std::collections::BTreeSet<FontRef> {
        self.texts()
            .iter()
            .flat_map(|(_, s)| s.runs.iter().map(|r| r.font.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(s: &TextSpec) -> Vec<(&str, f64)> {
        s.runs.iter().map(|r| (r.text.as_str(), r.size)).collect()
    }

    #[test]
    fn req_05_015_restyle_and_edit_keep_styles() {
        let mut s = TextSpec {
            runs: vec![Run {
                text: "żółw".into(),
                ..Run::default()
            }],
            ..TextSpec::default()
        };
        s.restyle(1, 3, |r| r.size = 5.0);
        assert_eq!(runs(&s), [("ż", 10.0), ("ół", 5.0), ("w", 10.0)]);
        s.set_text("żółty w");
        assert_eq!(runs(&s), [("ż", 10.0), ("ółty ", 5.0), ("w", 10.0)]);
        s.set_text("");
        assert_eq!(s.runs.len(), 1);
        s.set_text("abc");
        assert_eq!(s.plain(), "abc");
        s.restyle(0, 3, |r| r.size = 7.0);
        assert_eq!(runs(&s), [("abc", 7.0)]);
    }
}
