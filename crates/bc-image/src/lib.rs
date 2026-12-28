//! bc-image — obrazy rastrowe (ADR 0017): import i osadzanie plików, piramida do
//! wyświetlania, przetwarzanie na siatkę lasera i dithery.
//!
//! Podgląd, eksport i planer używają tej samej klasy [`Raster`], więc zawsze widzą
//! te same piksele.

mod codec;
mod curve;
mod decoded;
mod diffuse;
mod fit;
mod heic;
mod raster;
mod trace;

use std::sync::{Arc, Mutex, OnceLock};

use bc_doc::{Document, ImageSettings, Kind, Object};
use bc_geom::Affine;

mod relief;
pub use relief::shaded_relief;

pub use codec::{
    cut_out, decode, embed, embed_limited, encode, png_gray16, png_raw, samples, Embedded,
    OutFormat, Samples8, MAX_PIXELS, MAX_SIDE,
};
pub use decoded::{Decoded, Tile};
pub use raster::{tone_lut, Grid, Placement, Raster, MAX_GRID};
pub use trace::{trace, TraceOptions, Traced};

/// Nazwa modułu, używana przez `burncraft-cli version`.
pub const MODULE: &str = "bc-image";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ImageError {
    #[error("nieobsługiwany plik obrazu: {0}")]
    Unsupported(String),
    #[error("obraz za duży: {0}")]
    TooLarge(String),
    #[error("uszkodzony obraz: {0}")]
    Broken(String),
    #[error("{0}")]
    Invalid(String),
    #[error("brak danych obrazu {0} w dokumencie")]
    Missing(String),
}

/// Zdekodowane obrazy w pamięci: ostatnio używane, razem najwyżej tyle bajtów.
const DECODED_BUDGET: usize = 1 << 30;

type Cached = Vec<(String, Arc<Decoded>)>;

fn cache() -> &'static Mutex<Cached> {
    static C: OnceLock<Mutex<Cached>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Czy zawartość to obsługiwany plik obrazu.
pub fn is_image(data: &[u8]) -> bool {
    codec::format_of(data).is_ok() || heic::is_heic(data)
}

/// Dekoduje dane osadzone w dokumencie; nazwa jest skrótem treści, więc jest kluczem
/// pamięci podręcznej wspólnej dla okna, podglądu i planera.
pub fn decode_cached(source: &str, data: &[u8]) -> Result<Arc<Decoded>, ImageError> {
    let hit = |c: &mut Cached| {
        let i = c.iter().position(|(n, _)| n == source)?;
        let e = c.remove(i);
        c.push(e);
        c.last().map(|(_, d)| d.clone())
    };
    let lock = || cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(d) = hit(&mut lock()) {
        return Ok(d);
    }
    let d = Arc::new(decode(data)?);
    let mut c = lock();
    if let Some(d) = hit(&mut c) {
        return Ok(d);
    }
    c.push((source.to_string(), d.clone()));
    while c.len() > 1 && c.iter().map(|(_, d)| d.bytes()).sum::<usize>() > DECODED_BUDGET {
        c.remove(0);
    }
    Ok(d)
}

/// Przetworzony obraz: `placement` w układzie świata, linie skanowania co `interval`
/// pod kątem `angle` (°).
pub fn raster(
    source: &str,
    data: &[u8],
    settings: &ImageSettings,
    placement: &Placement,
    interval: f64,
    angle: f64,
) -> Result<Raster, ImageError> {
    let d = decode_cached(source, data)?;
    Ok(Raster::new(d, settings, placement, interval, angle)?.shared(source, settings))
}

/// Obraz do pokazania (bez ditheru) z pikselem `step` mm: korekty, przycięcie, lustro i maska.
pub fn view(
    source: &str,
    data: &[u8],
    settings: &ImageSettings,
    placement: &Placement,
    step: f64,
) -> Result<Raster, ImageError> {
    let mut s = ImageSettings {
        mode: bc_doc::ImageMode::Grayscale,
        dpi: None,
        // promień ostrzenia jest w punktach lasera, a moc nie jest odcieniem na ekranie
        sharpen: 0.0,
        power_curve: Vec::new(),
        ..settings.clone()
    };
    if s.pass_through {
        s = ImageSettings {
            mode: s.mode,
            mirror_x: s.mirror_x,
            mirror_y: s.mirror_y,
            crop: s.crop,
            mask: s.mask,
            ..Default::default()
        };
    }
    // ogromny obraz przy dużym powiększeniu: ziarno nie drobniejsze niż 1/8192 boku
    let [a, b, c, d, _, _] = placement.affine.as_coeffs();
    let side = (placement.w * a.hypot(b)).max(placement.h * c.hypot(d));
    raster(source, data, &s, placement, step.max(side / 8192.0), 0.0)
}

/// Przetworzony obraz obiektu `o` (rodzic ma transformację `parent`).
pub fn raster_of(
    doc: &Document,
    o: &Object,
    parent: Affine,
    interval: f64,
    angle: f64,
) -> Result<Raster, ImageError> {
    let Kind::Image {
        source,
        w,
        h,
        settings,
    } = &o.kind
    else {
        return Err(ImageError::Invalid(format!(
            "obiekt {} nie jest obrazem",
            o.id
        )));
    };
    let data = doc
        .images
        .get(source)
        .ok_or_else(|| ImageError::Missing(source.clone()))?;
    let p = Placement {
        w: *w,
        h: *h,
        affine: parent * o.affine(),
    };
    raster(source, data, settings, &p, interval, angle)
}
