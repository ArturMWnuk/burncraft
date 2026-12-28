//! Obiekt obrazu: ustawienia przetwarzania i dane w dokumencie (ADR 0017).

use std::collections::BTreeSet;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{DocError, Document, Kind};

/// Największe DPI siatki lasera.
pub const MAX_DPI: f64 = 25_400.0;

/// Sposób zamiany odcieni szarości na wiązkę (§6.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    /// Jeden próg: ciemniejsze piksele z wiązką.
    Threshold,
    /// Macierz Bayera 8 × 8.
    Ordered,
    Atkinson,
    /// Floyd–Steinberg.
    #[default]
    Dither,
    Stucki,
    Jarvis,
    Sierra,
    Burkes,
    /// Skupione kropki pod kątem 45°, jak w druku gazetowym.
    Newsprint,
    /// Moc zależna od szarości, od `power_min` do `power_max`.
    Grayscale,
    /// Kropki o zmiennej wielkości (`halftone`).
    Halftone,
    /// Same krawędzie, jak szkic ołówkiem (`sketch`).
    Sketch,
    /// Cieniowanie długością impulsu, dla rur CO2 (`pulse`).
    Pulse,
    /// Mapa głębi cięta warstwami: ciemniejsze miejsca dostają więcej przejść (`depth`).
    Slice,
    /// Mapa głębi 8-bit: moc proporcjonalna do głębokości, 256 poziomów.
    Depth,
    /// Mapa głębi 16-bit: 65 536 poziomów mocy, do głębokiego grawerowania galvo.
    Depth16,
}

impl ImageMode {
    /// Czy obraz jest mapą głębi (czarne = najgłębiej).
    pub fn is_depth(self) -> bool {
        matches!(
            self,
            ImageMode::Slice | ImageMode::Depth | ImageMode::Depth16
        )
    }
}

/// Kształt kropki trybu Halftone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HalftoneShape {
    #[default]
    Round,
    Ellipse,
    Diamond,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Halftone {
    /// Gęstość kropek: linie na cal, 1–1000.
    pub lpi: f64,
    /// Kąt rastra w stopniach względem obszaru roboczego.
    pub angle: f64,
    pub shape: HalftoneShape,
}

impl Default for Halftone {
    fn default() -> Self {
        Halftone {
            lpi: 40.0,
            angle: 45.0,
            shape: HalftoneShape::Round,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Sketch {
    /// Grubość kresek: promień rozmycia tła w punktach lasera, 0,3–50.
    pub radius: f64,
    /// Siła kresek, 0,1–20.
    pub strength: f64,
}

impl Default for Sketch {
    fn default() -> Self {
        Sketch {
            radius: 4.0,
            strength: 4.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Pulse {
    /// Długość komórki wzdłuż linii, mm (0,05–10): w każdej najwyżej jeden impuls.
    pub cell: f64,
    /// Najkrótszy impuls, mm; nie dłuższy niż komórka.
    pub min: f64,
}

impl Default for Pulse {
    fn default() -> Self {
        Pulse {
            cell: 0.5,
            min: 0.2,
        }
    }
}

/// Najwięcej warstw trybu Slice.
pub const MAX_SLICES: u32 = 256;

/// Mapa głębi: czarne miejsca leżą najgłębiej, białe zostają na powierzchni.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Depth {
    /// Zamierzona głębokość czarnego, mm (0,01–100): podgląd reliefu i `follow_focus`.
    pub relief: f64,
    /// Tryb Slice: liczba warstw, 1–256.
    pub slices: u32,
    /// Tryb Slice: obrót linii skanowania między warstwami, stopnie.
    pub rotate: f64,
    /// Tryb Slice: opuszczaj oś Z o relief / slices na każdą warstwę.
    pub follow_focus: bool,
}

impl Default for Depth {
    fn default() -> Self {
        Depth {
            relief: 1.0,
            slices: 10,
            rotate: 0.0,
            follow_focus: false,
        }
    }
}

/// Najwięcej punktów krzywej.
pub const MAX_CURVE: usize = 32;

/// Maska: obraz jest wypalany wewnątrz ścieżki (albo na zewnątrz przy `invert`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageMask {
    /// Ścieżka SVG w układzie lokalnym obrazu, mm.
    pub d: String,
    #[serde(default)]
    pub invert: bool,
}

/// Ustawienia przetwarzania obrazu; oryginał nie jest zmieniany.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ImageSettings {
    pub mode: ImageMode,
    /// Próg trybu Threshold, 0–255: jaśniejsze i równe progowi zostają białe.
    pub threshold: u8,
    /// −100…100
    pub brightness: f64,
    /// −100…100
    pub contrast: f64,
    /// 0,1…10; większa gamma rozjaśnia półcienie.
    pub gamma: f64,
    pub negative: bool,
    pub mirror_x: bool,
    pub mirror_y: bool,
    /// Piksel pliku = piksel lasera, bez korekt i ditheru.
    pub pass_through: bool,
    /// DPI siatki lasera; brak = odstęp linii warstwy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dpi: Option<f64>,
    /// Przycięcie [x, y, szerokość, wysokość] w pikselach oryginału od lewego górnego rogu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<[u32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask: Option<ImageMask>,
    /// Ostrzenie w procentach, 0–500.
    pub sharpen: f64,
    /// Promień ostrzenia w punktach lasera, 0,3–50.
    pub sharpen_radius: f64,
    /// Wyrównanie histogramu: odcienie rozłożone równo na cały zakres.
    pub equalize: bool,
    /// Jasność 0–254, do której wiązka ma pełną moc.
    pub black_point: u8,
    /// Jasność 1–255, od której nie ma wiązki.
    pub white_point: u8,
    /// Krzywa tonalna: punkty [jasność wejściowa, wyjściowa] 0–255; pusta = bez zmian.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub curve: Vec<[f64; 2]>,
    /// Krzywa mocy trybu Grayscale: punkty [zaczernienie %, moc %] 0–100; pusta = bez zmian.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub power_curve: Vec<[f64; 2]>,
    pub halftone: Halftone,
    pub sketch: Sketch,
    pub pulse: Pulse,
    pub depth: Depth,
}

impl Default for ImageSettings {
    fn default() -> Self {
        ImageSettings {
            mode: ImageMode::default(),
            threshold: 128,
            brightness: 0.0,
            contrast: 0.0,
            gamma: 1.0,
            negative: false,
            mirror_x: false,
            mirror_y: false,
            pass_through: false,
            dpi: None,
            crop: None,
            mask: None,
            sharpen: 0.0,
            sharpen_radius: 1.5,
            equalize: false,
            black_point: 0,
            white_point: 255,
            curve: Vec::new(),
            power_curve: Vec::new(),
            halftone: Halftone::default(),
            sketch: Sketch::default(),
            pulse: Pulse::default(),
            depth: Depth::default(),
        }
    }
}

impl ImageSettings {
    pub fn validate(&self) -> Result<(), String> {
        let range = |name: &str, v: f64, lo: f64, hi: f64| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("{name}: {lo}–{hi}"))
            }
        };
        range("brightness", self.brightness, -100.0, 100.0)?;
        range("contrast", self.contrast, -100.0, 100.0)?;
        range("gamma", self.gamma, 0.1, 10.0)?;
        range("sharpen", self.sharpen, 0.0, 500.0)?;
        range("sharpen_radius", self.sharpen_radius, 0.3, 50.0)?;
        if self.black_point >= self.white_point {
            return Err("black_point musi być mniejszy niż white_point".into());
        }
        let curve = |name: &str, c: &[[f64; 2]], max: f64| {
            if c.is_empty() {
                return Ok(());
            }
            if c.len() < 2 || c.len() > MAX_CURVE {
                return Err(format!("{name}: od 2 do {MAX_CURVE} punktów"));
            }
            for p in c {
                range(name, p[0], 0.0, max)?;
                range(name, p[1], 0.0, max)?;
            }
            if c.windows(2).any(|w| w[1][0] - w[0][0] < 1e-6) {
                return Err(format!("{name}: pierwsze współrzędne punktów muszą rosnąć"));
            }
            Ok(())
        };
        curve("curve", &self.curve, 255.0)?;
        curve("power_curve", &self.power_curve, 100.0)?;
        range("halftone.lpi", self.halftone.lpi, 1.0, 1000.0)?;
        range("halftone.angle", self.halftone.angle, -360.0, 360.0)?;
        range("sketch.radius", self.sketch.radius, 0.3, 50.0)?;
        range("sketch.strength", self.sketch.strength, 0.1, 20.0)?;
        range("pulse.cell", self.pulse.cell, 0.05, 10.0)?;
        range("pulse.min", self.pulse.min, 0.0, self.pulse.cell)?;
        range("depth.relief", self.depth.relief, 0.01, 100.0)?;
        range("depth.rotate", self.depth.rotate, -360.0, 360.0)?;
        if !(1..=MAX_SLICES).contains(&self.depth.slices) {
            return Err(format!("depth.slices: 1–{MAX_SLICES}"));
        }
        if let Some(d) = self.dpi {
            range("dpi", d, 1.0, MAX_DPI)?;
        }
        if let Some([_, _, w, h]) = self.crop {
            if w == 0 || h == 0 {
                return Err("crop: szerokość i wysokość ≥ 1 px".into());
            }
        }
        if let Some(m) = &self.mask {
            let p = bc_geom::parse_svg_path(&m.d).map_err(|e| format!("mask: {e}"))?;
            if p.elements().is_empty() || !bc_geom::within_limits(&p) {
                return Err("mask: pusta ścieżka albo poza zakresem".into());
            }
        }
        Ok(())
    }
}

/// Rozszerzenie danych osadzanego obrazu po sygnaturze (PNG albo TIFF).
fn extension(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        Some("tif")
    } else {
        None
    }
}

/// Nazwa danych obrazu: skrót treści i rozszerzenie. `None` = nie PNG ani TIFF.
pub fn image_name(data: &[u8]) -> Option<String> {
    let ext = extension(data)?;
    let hash: String = Sha256::digest(data)
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(format!("{hash}.{ext}"))
}

impl Document {
    /// Dodaje dane obrazu (PNG albo TIFF) i zwraca ich nazwę. Ta sama treść jest trzymana raz.
    pub fn add_image(&mut self, data: Arc<[u8]>) -> Result<String, DocError> {
        let name = image_name(&data)
            .ok_or_else(|| DocError::Invalid("dane obrazu: tylko PNG albo TIFF".into()))?;
        self.images.entry(name.clone()).or_insert(data);
        Ok(name)
    }

    /// Nazwy danych używanych przez obiekty.
    pub fn image_sources(&self) -> BTreeSet<&str> {
        self.all_objects()
            .into_iter()
            .filter_map(|o| match &o.kind {
                Kind::Image { source, .. } => Some(source.as_str()),
                _ => None,
            })
            .collect()
    }
}
