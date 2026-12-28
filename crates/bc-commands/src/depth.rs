//! Mapy głębi i usuwanie tła (REQ-02-022, REQ-06-013…015, REQ-06-031; ADR 0021 §1, §3).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use base64::Engine;
use bc_doc::{Depth, ImageMode, ImageSettings, Kind, ObjectId};
use bc_segment::{Model, Rgb};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::edit::{check_unlocked, invalid};
use crate::images::{image, image_err, merged, original};
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session, Workbench};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Zadanie na maszynie: długie polecenie opóźniłoby przycisk Stop.
pub(crate) fn no_job(w: &Workbench, what: &str) -> Result<(), CmdError> {
    use bc_drivers::driver::JobStatus;
    let mut m = w
        .active()
        .machines
        .lock()
        .map_err(|_| CmdError::new("failed", "urządzenia"))?;
    for name in m.connected() {
        let busy = m
            .driver(&name)
            .is_some_and(|d| matches!(d.job().status, JobStatus::Running | JobStatus::Paused));
        if busy {
            return Err(CmdError::new(
                "invalid_state",
                format!("{what} poczeka: na urządzeniu {name} trwa zadanie"),
            ));
        }
    }
    Ok(())
}

// ---------- depth.add ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddParams {
    /// Mapa głębi: PNG albo TIFF (najlepiej 16 bitów) lub inny obraz. Ciemne = głęboko.
    #[serde(default)]
    path: Option<String>,
    /// Zawartość pliku zamiast ścieżki (base64).
    #[serde(default)]
    data_base64: Option<String>,
    /// Lewy dolny róg w mm.
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    /// Szerokość w mm; brak = z pliku.
    #[serde(default)]
    width: Option<f64>,
    /// Wysokość w mm; brak = z proporcji.
    #[serde(default)]
    height: Option<f64>,
    #[serde(default)]
    layer: Option<u8>,
    /// Zamierzona głębokość najgłębszego miejsca, mm (0,01–100).
    #[serde(default)]
    relief: Option<f64>,
    /// slice (warstwa po warstwie), depth (moc wg głębi, 8 bitów) albo depth16 (16 bitów); brak = depth16 dla pliku 16-bitowego, inaczej depth.
    #[serde(default)]
    mode: Option<ImageMode>,
    /// Tryb slice: liczba warstw 1–256.
    #[serde(default)]
    slices: Option<u32>,
    /// true = jasne miejsca są głębokie.
    #[serde(default)]
    invert: bool,
}

#[derive(Serialize, JsonSchema)]
struct AddResult {
    id: ObjectId,
    layer: u8,
    pixels: [u32; 2],
    /// Bity na próbkę w pliku: 8 albo 16.
    bits: u8,
    mode: ImageMode,
    /// Rozmiar na materiale w mm.
    size: [f64; 2],
    relief: f64,
    warnings: Vec<String>,
}

fn depth_add(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: AddParams = parse(p)?;
    if p.mode.is_some_and(|m| !m.is_depth()) {
        return Err(invalid("mode: slice, depth albo depth16"));
    }
    let depth = Depth {
        relief: p.relief.unwrap_or(Depth::default().relief),
        slices: p.slices.unwrap_or(Depth::default().slices),
        ..Depth::default()
    };
    let r = crate::images::image_place(
        s,
        json!({
            "path": p.path, "data_base64": p.data_base64, "x": p.x, "y": p.y,
            "width": p.width, "height": p.height, "layer": p.layer,
            "settings": {"mode": p.mode.unwrap_or(ImageMode::Depth), "depth": depth, "negative": p.invert},
        }),
    )?;
    let id = r["id"]
        .as_u64()
        .ok_or_else(|| CmdError::new("failed", "obraz"))?;
    let (_, source, _) = image(&s.doc, id)?;
    let (w, h, bits) = original(&s.doc, source)?;
    let mode = p.mode.unwrap_or(if bits > 8 {
        ImageMode::Depth16
    } else {
        ImageMode::Depth
    });
    if let Some(Kind::Image { settings, .. }) = s.doc.find_mut(id).map(|o| &mut o.kind) {
        settings.mode = mode;
    }
    let mut warnings: Vec<String> =
        serde_json::from_value(r["warnings"].clone()).unwrap_or_default();
    if bits <= 8 && mode != ImageMode::Slice {
        warnings.push("mapa ma tylko 256 poziomów głębi (8 bitów) — na łagodnych stokach mogą być widoczne stopnie".into());
    }
    ok(AddResult {
        id,
        layer: serde_json::from_value(r["layer"].clone()).unwrap_or(0),
        pixels: [w, h],
        bits,
        mode,
        size: serde_json::from_value(r["size"].clone()).unwrap_or_default(),
        relief: depth.relief,
        warnings,
    })
}

// ---------- depth.preview ----------

fn d_size() -> u32 {
    512
}

fn one() -> f64 {
    1.0
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewParams {
    /// Obraz z mapą głębi.
    id: ObjectId,
    /// Dłuższy bok w pikselach (16–1024).
    #[serde(default = "d_size")]
    max_size: u32,
    /// Przewyższenie rysunku (1–50): 1 = proporcje prawdziwe.
    #[serde(default = "one")]
    exaggerate: f64,
    /// Ustawienia do wypróbowania bez zmiany dokumentu (pola jak w image.set).
    #[serde(default)]
    settings: Option<Map<String, Value>>,
}

#[derive(Serialize, JsonSchema)]
struct PreviewResult {
    width: u32,
    height: u32,
    /// Głębokość najgłębszego i najpłytszego miejsca, mm (zamierzona, nie zmierzona).
    depth: [f64; 2],
    /// Relief oświetlony z lewej góry, PNG (base64).
    png: String,
}

fn depth_preview(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PreviewParams = parse(p)?;
    if !(16..=1024).contains(&p.max_size) || !(1.0..=50.0).contains(&p.exaggerate) {
        return Err(invalid("max_size: 16–1024, exaggerate: 1–50"));
    }
    let (o, source, old) = image(&s.doc, p.id)?;
    let mut st: ImageSettings = match p.settings {
        Some(patch) => merged(old, patch)?,
        None => old.clone(),
    };
    let Kind::Image { w, h, .. } = o.kind else {
        return Err(invalid("to nie jest obraz"));
    };
    let relief = st.depth.relief;
    (st.mode, st.dpi) = (ImageMode::Depth16, None);
    let data = s
        .doc
        .images
        .get(source)
        .ok_or_else(|| image_err(bc_image::ImageError::Missing(source.into())))?;
    let place = bc_image::Placement {
        w,
        h,
        affine: bc_geom::Affine::IDENTITY,
    };
    let pitch = w.max(h) / f64::from(p.max_size);
    let r = bc_image::raster(source, data, &st, &place, pitch, 0.0).map_err(image_err)?;
    let (px, range) = bc_image::shaded_relief(&r, relief, p.exaggerate);
    let png = bc_image::png_raw(&px, r.cols(), r.rows(), 1).map_err(image_err)?;
    ok(PreviewResult {
        width: r.cols(),
        height: r.rows(),
        depth: range,
        png: B64.encode(png),
    })
}

// ---------- usuwanie tła ----------

const KEY: &str = "background";

fn model_path(w: &Workbench) -> Result<Option<String>, CmdError> {
    let Some(p) = &w.prefs else { return Ok(None) };
    Ok(p.load()?[KEY]["model"].as_str().map(str::to_string))
}

/// Własny model zostaje w pamięci: duży plik wczytuje się kilka sekund.
type Cached = Option<(PathBuf, Option<SystemTime>, Arc<Model>)>;
static OWN: Mutex<Cached> = Mutex::new(None);

fn seg_err(e: bc_segment::SegmentError) -> CmdError {
    CmdError::new("failed", e.to_string())
}

fn load(path: &str) -> Result<Arc<Model>, CmdError> {
    let f = PathBuf::from(path);
    let err = |e: std::io::Error| CmdError::new("failed", format!("{path}: {e}"));
    let m = std::fs::metadata(&f).map_err(err)?;
    let time = m.modified().ok();
    let mut own = OWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, t, model)) = &*own {
        if *p == f && *t == time {
            return Ok(model.clone());
        }
    }
    if !m.is_file() || m.len() > bc_segment::MAX_MODEL {
        return Err(invalid(format!("{path}: to nie jest plik modelu")));
    }
    let model = Arc::new(Model::load(&std::fs::read(&f).map_err(err)?).map_err(seg_err)?);
    *own = Some((f, time, model.clone()));
    Ok(model)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ModelParams {
    /// Plik ONNX modelu U²-Net albo IS-Net; null przywraca model z programu. Bez pola tylko odczyt.
    #[serde(default, deserialize_with = "some")]
    path: Option<Option<String>>,
}

/// Odróżnia `null` od braku pola.
fn some<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

#[derive(Serialize, JsonSchema)]
struct ModelResult {
    /// Własny plik modelu; null = model z programu.
    path: Option<String>,
}

fn background_model(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: ModelParams = parse(p)?;
    if let Some(path) = p.path {
        let path = path.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
        if let Some(f) = &path {
            no_job(w, "sprawdzenie modelu")?;
            load(f)?;
        }
        let st = w.prefs.as_ref().ok_or_else(|| {
            CmdError::new("invalid_state", "własny model wymaga katalogu preferencji")
        })?;
        let mut all = st.load()?;
        if !all[KEY].is_object() {
            all[KEY] = json!({});
        }
        all[KEY]["model"] = json!(path);
        st.save(&all)?;
    }
    ok(ModelResult {
        path: model_path(w)?,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BackgroundParams {
    /// Obraz; brak = zaznaczony.
    #[serde(default)]
    id: Option<ObjectId>,
    /// Ostra krawędź: piksele o pewności poniżej progu (1–254) znikają, reszta zostaje w całości. Brak = miękka krawędź.
    #[serde(default)]
    threshold: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
struct BackgroundResult {
    id: ObjectId,
    /// Część obrazu, która została, 0–1.
    kept: f64,
    /// Własny plik modelu; null = model z programu.
    model: Option<String>,
}

fn remove_background(w: &mut Workbench, p: Value) -> Result<Value, CmdError> {
    let p: BackgroundParams = parse(p)?;
    if p.threshold.is_some_and(|t| !(1..=254).contains(&t)) {
        return Err(invalid("threshold: 1–254"));
    }
    no_job(w, "usuwanie tła")?;
    let path = model_path(w)?;
    let s = w.active();
    let id = match p.id {
        Some(id) => id,
        None => match s.selection.as_slice() {
            [id] => *id,
            _ => return Err(invalid("zaznacz jeden obraz albo podaj id")),
        },
    };
    let (_, source, _) = image(&s.doc, id)?;
    check_unlocked(&s.doc, &[id], false)?;
    let data = s
        .doc
        .images
        .get(source)
        .cloned()
        .ok_or_else(|| image_err(bc_image::ImageError::Missing(source.into())))?;
    let i = bc_image::samples(&data).map_err(image_err)?;
    let px = if i.channels == 1 {
        i.px.iter().flat_map(|v| [*v; 3]).collect()
    } else {
        i.px
    };
    let model = match &path {
        Some(f) => load(f)?,
        None => Model::builtin().map_err(seg_err)?,
    };
    let mut mask = model
        .mask(Rgb {
            w: i.w,
            h: i.h,
            px: &px,
        })
        .map_err(seg_err)?;
    if let Some(t) = p.threshold {
        mask.iter_mut()
            .for_each(|v| *v = if u32::from(*v) >= t { 255 } else { 0 });
    }
    let kept = mask.iter().map(|v| f64::from(*v)).sum::<f64>() / (255.0 * mask.len().max(1) as f64);
    if kept < 0.001 {
        return Err(CmdError::new(
            "failed",
            "model nie znalazł na obrazie przedmiotu — obraz bez zmian",
        ));
    }
    let png = bc_image::cut_out(&data, &mask).map_err(image_err)?;
    let doc = &mut w.active_mut().doc;
    let new = doc.add_image(png.into())?;
    if let Some(Kind::Image { source, .. }) = doc.find_mut(id).map(|o| &mut o.kind) {
        *source = new;
    }
    ok(BackgroundResult {
        id,
        kept,
        model: path,
    })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    crate::edit::add::<AddParams, AddResult>(r, "depth.add", "Wstaw mapę głębi", "Wstawia model 3D zapisany jako mapa głębi (PNG lub TIFF 8/16 bitów) do grawerowania reliefu: ciemne miejsca są głębokie, relief to zamierzona głębokość w mm. Tryb slice wypala warstwa po warstwie, depth i depth16 zmieniają moc.", Design, true, &["REQ-02-022", "REQ-06-013", "REQ-06-014", "REQ-06-015"], depth_add);
    crate::edit::add::<PreviewParams, PreviewResult>(r, "depth.preview", "Podgląd reliefu", "Rysuje relief z mapy głębi oświetlony z boku. Pokazuje zamierzony kształt; prawdziwa głębokość zależy od materiału i lasera.", Read, false, &["REQ-02-022"], depth_preview);
    crate::workbench::add::<BackgroundParams, BackgroundResult>(r, "image.remove_background", "Usuń tło", "Usuwa tło obrazu modelem działającym na tym komputerze, bez internetu. Tło staje się przezroczyste, czyli niewypalane; rozmiar i położenie zostają.", Design, true, None, &["REQ-06-031"], remove_background);
    crate::workbench::add::<ModelParams, ModelResult>(r, "image.background_model", "Model usuwania tła", "Pokazuje albo zmienia model usuwania tła: wbudowany mały U²-Net albo własny plik ONNX (U²-Net, IS-Net).", Design, false, None, &["REQ-06-031"], background_model);
}
