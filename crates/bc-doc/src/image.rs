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
}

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
