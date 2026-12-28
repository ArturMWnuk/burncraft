//! Import plików obrazów (ADR 0017 §3).

use std::sync::Arc;

use bc_doc::{Document, ImageSettings, Kind, Layer, LayerMode, LayerRole};
use bc_geom::Affine;

use crate::{next_custom_index, Imported, IoError, Item};

/// Rozdzielczość plików, które jej nie podają.
pub const DEFAULT_DPI: f64 = 96.0;

pub(crate) fn image_err(e: bc_image::ImageError) -> IoError {
    match e {
        bc_image::ImageError::Unsupported(m) => IoError::Unsupported(m),
        e => IoError::Parse(e.to_string()),
    }
}

/// Dane i obiekt z pliku obrazu; rozmiar wg DPI pliku (`dpi` go zastępuje).
pub fn import(data: &[u8], name: &str) -> Result<Imported, IoError> {
    import_dpi(data, name, None)
}

pub(crate) fn import_dpi(data: &[u8], name: &str, dpi: Option<f64>) -> Result<Imported, IoError> {
    let e = bc_image::embed(data).map_err(image_err)?;
    let mut out = Imported {
        warnings: e.warnings.clone(),
        fit_images: true,
        ..Default::default()
    };
    let d = dpi
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| [d, d])
        .or(e.dpi)
        .unwrap_or([DEFAULT_DPI; 2]);
    let kind = Kind::Image {
        source: add_data(&mut out, e.data)?,
        w: f64::from(e.width) * 25.4 / d[0],
        h: f64::from(e.height) * 25.4 / d[1],
        settings: ImageSettings::default(),
    };
    out.items.push(Item {
        kind,
        transform: Affine::IDENTITY,
        color_key: None,
        name_key: None,
        name: Some(name.to_string()),
    });
    Ok(out)
}

/// Dokłada dane obrazu do wyniku importu i zwraca ich nazwę.
pub(crate) fn add_data(out: &mut Imported, data: Arc<[u8]>) -> Result<String, IoError> {
    let name = bc_doc::image_name(&data)
        .ok_or_else(|| IoError::Parse("dane obrazu: tylko PNG albo TIFF".into()))?;
    out.images.entry(name.clone()).or_insert(data);
    Ok(name)
}

/// Warstwa dla obrazów: istniejąca w trybie Image albo pierwsza wolna, przestawiona na
/// ten tryb. Warstwa 0 zostaje dla rysowania, a warstwy z obiektami się nie zmieniają.
pub fn image_layer(doc: &mut Document) -> Result<u8, IoError> {
    let cut = |l: &&Layer| l.role == LayerRole::Cut;
    if let Some(l) = doc
        .layers
        .iter()
        .filter(cut)
        .find(|l| l.mode == LayerMode::Image && l.output && l.show)
    {
        return Ok(l.index);
    }
    let used: std::collections::HashSet<u8> = doc.all_objects().iter().map(|o| o.layer).collect();
    let free = doc
        .layers
        .iter()
        .filter(cut)
        .find(|l| l.index != 0 && l.output && l.show && !used.contains(&l.index))
        .map(|l| l.index);
    let i = match free {
        Some(i) => i,
        None => {
            let i = next_custom_index(doc)?;
            doc.layers.push(Layer::default_for(i));
            i
        }
    };
    doc.layer_mut(i)?.mode = LayerMode::Image;
    Ok(i)
}

/// Podana warstwa: pusta przechodzi w tryb Image, używana zostaje bez zmian
/// (`false` = obraz nie zostanie na niej wypalony).
pub fn use_layer(doc: &mut Document, index: u8) -> Result<bool, IoError> {
    let used = doc.all_objects().iter().any(|o| o.layer == index);
    let l = doc.layer_mut(index)?;
    if l.mode != LayerMode::Image && !used {
        l.mode = LayerMode::Image;
    }
    Ok(l.mode == LayerMode::Image)
}
