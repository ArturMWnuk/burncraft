//! Obrazy jako polecenia (M4.2, ADR 0017): wstawianie, ustawienia, przycięcie, maska,
//! podgląd 1:1 siatki lasera i zapis przetworzonej bitmapy.

use base64::Engine;
use bc_doc::{Document, ImageMask, ImageSettings, Kind, LayerMode, LayerRole, Object, ObjectId};
use bc_geom::ops::{self, BoolOp};
use bc_geom::Affine;
use bc_image::{ImageError, OutFormat, Raster};
use bc_io::image_file;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::builtin::{ensure_in_range, finite, positive, IdResult, IdsResult};
use crate::edit::{add, check_unlocked, geom, insert_paths, invalid, place_of, world_path};
use crate::files::io_err;
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Największy bok kafelka podglądu po powiększeniu.
const MAX_TILE: u32 = 4096;

pub(crate) fn image_err(e: ImageError) -> CmdError {
    match e {
        ImageError::Missing(_) => CmdError::new("failed", e.to_string()),
        e => invalid(e.to_string()),
    }
}

/// Obiekt obrazu albo zrozumiała odmowa.
pub(crate) fn image(
    doc: &Document,
    id: ObjectId,
) -> Result<(&Object, &str, &ImageSettings), CmdError> {
    let o = doc
        .find(id)
        .ok_or_else(|| CmdError::new("not_found", format!("nie znaleziono obiektu {id}")))?;
    match &o.kind {
        Kind::Image {
            source, settings, ..
        } => Ok((o, source, settings)),
        k => Err(invalid(format!(
            "obiekt {id} ({}) nie jest obrazem",
            k.type_name()
        ))),
    }
}

/// Ustawienia po dopisaniu zmienianych pól; `null` przywraca wartość domyślną.
pub(crate) fn merged(
    old: &ImageSettings,
    patch: Map<String, Value>,
) -> Result<ImageSettings, CmdError> {
    let mut v = serde_json::to_value(old).map_err(|e| CmdError::new("failed", e.to_string()))?;
    let m = v.as_object_mut().expect("ustawienia są obiektem");
    for (k, x) in patch {
        if x.is_null() {
            m.remove(&k);
        } else {
            m.insert(k, x);
        }
    }
    let s: ImageSettings = serde_json::from_value(v).map_err(|e| invalid(e.to_string()))?;
    s.validate().map_err(invalid)?;
    Ok(s)
}

/// Rozmiar oryginału w pikselach i głębia bitowa.
pub(crate) fn original(doc: &Document, source: &str) -> Result<(u32, u32, u8), CmdError> {
    let data = doc
        .images
        .get(source)
        .ok_or_else(|| image_err(ImageError::Missing(source.into())))?;
    let d = bc_image::decode_cached(source, data).map_err(image_err)?;
    Ok((d.width, d.height, d.bits))
}

fn check_crop(crop: [u32; 4], (w, h, _): (u32, u32, u8)) -> Result<(), CmdError> {
    let [x, y, cw, ch] = crop;
    let fits = |a: u32, n: u32, max: u32| n > 0 && a.checked_add(n).is_some_and(|e| e <= max);
    if fits(x, cw, w) && fits(y, ch, h) {
        Ok(())
    } else {
        Err(invalid(format!("przycięcie poza obrazem {w} × {h} px")))
    }
}

/// Obraz na siatce lasera swojej warstwy — te same piksele, które wypali zadanie.
fn on_laser_grid(
    s: &Session,
    id: ObjectId,
    settings: Option<ImageSettings>,
) -> Result<Raster, CmdError> {
    let (o, ..) = image(&s.doc, id)?;
    let mut o = o.clone();
    if let (Some(new), Kind::Image { settings, .. }) = (settings, &mut o.kind) {
        **settings = new;
    }
    let p = &s.doc.layer(o.layer)?.params;
    let parent = s.doc.parent_affine(id).unwrap_or(Affine::IDENTITY);
    bc_image::raster_of(&s.doc, &o, parent, p.interval, p.scan_angle).map_err(image_err)
}

// ---------- image.place ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlaceParams {
    /// Plik PNG, JPG, BMP, GIF, TIFF (8/16 bit), WebP albo HEIC (kodekiem systemu).
    #[serde(default)]
    path: Option<String>,
    /// Zawartość pliku zamiast ścieżki (base64).
    #[serde(default)]
    data_base64: Option<String>,
    /// Lewy dolny róg w mm (domyślnie 0, 0).
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    /// Szerokość w mm; bez niej i bez height — wg DPI, zmniejszona do obszaru roboczego.
    #[serde(default)]
    width: Option<f64>,
    /// Wysokość w mm; podana tylko jedna wielkość zachowuje proporcje.
    #[serde(default)]
    height: Option<f64>,
    /// Warstwa w trybie Image albo pusta; domyślnie wybierana automatycznie.
    #[serde(default)]
    layer: Option<u8>,
    /// Rozdzielczość do wyliczenia rozmiaru zamiast zapisanej w pliku.
    #[serde(default)]
    dpi: Option<f64>,
    /// Ustawienia przetwarzania, np. {"mode": "jarvis", "contrast": 10}.
    #[serde(default)]
    settings: Option<Map<String, Value>>,
}

#[derive(Serialize, JsonSchema)]
struct PlaceResult {
    id: ObjectId,
    layer: u8,
    /// Rozmiar oryginału w pikselach.
    pixels: [u32; 2],
    /// Rozmiar na materiale w mm.
    size: [f64; 2],
    warnings: Vec<String>,
}

pub(crate) fn image_place(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PlaceParams = parse(p)?;
    let (data, name) = match (&p.path, &p.data_base64) {
        (Some(path), None) => {
            let path = std::path::Path::new(path);
            let data = std::fs::read(path)
                .map_err(|e| CmdError::new("failed", format!("{}: {e}", path.display())))?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            (data, name)
        }
        (None, Some(b)) => {
            let data = B64
                .decode(b.trim())
                .map_err(|e| invalid(format!("data_base64: {e}")))?;
            (data, None)
        }
        _ => return Err(invalid("podaj dokładnie jedno z: path, data_base64")),
    };
    let (x, y) = (finite("x", p.x)?, finite("y", p.y)?);
    if p.dpi.is_some_and(|d| !(d.is_finite() && d > 0.0)) {
        return Err(invalid("dpi musi być > 0"));
    }
    let settings = merged(&ImageSettings::default(), p.settings.unwrap_or_default())?;
    let mut e = bc_image::embed(&data).map_err(image_err)?;
    let mut warnings = std::mem::take(&mut e.warnings);
    let source = s.doc.add_image(e.data)?;
    let pixels = [e.width, e.height];
    let [_, _, cw, ch] = settings.crop.unwrap_or([0, 0, e.width, e.height]);
    if let Some(c) = settings.crop {
        check_crop(c, (e.width, e.height, e.bits))?;
    }
    let dpi = p
        .dpi
        .map(|d| [d, d])
        .or(e.dpi)
        .unwrap_or([image_file::DEFAULT_DPI; 2]);
    let (nw, nh) = (f64::from(cw) * 25.4 / dpi[0], f64::from(ch) * 25.4 / dpi[1]);
    let (w, h) = match (p.width, p.height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, nh * w / nw),
        (None, Some(h)) => (nw * h / nh, h),
        (None, None) => {
            let k = (s.doc.workspace.width / nw).min(s.doc.workspace.height / nh);
            if k < 1.0 {
                warnings.push(format!(
                    "obraz {nw:.0} × {nh:.0} mm zmniejszony do obszaru roboczego ({:.1} %)",
                    k * 100.0
                ));
            }
            (nw * k.min(1.0), nh * k.min(1.0))
        }
    };
    let (w, h) = (positive("width", w)?, positive("height", h)?);
    let layer = match p.layer {
        None => image_file::image_layer(&mut s.doc).map_err(io_err)?,
        Some(l) => {
            if !image_file::use_layer(&mut s.doc, l).map_err(io_err)? {
                return Err(invalid(format!(
                    "warstwa {l} ma kształty i nie jest w trybie Image — wybierz inną albo zmień jej tryb (layer.set)"
                )));
            }
            l
        }
    };
    let id = s.doc.add(
        layer,
        Kind::Image {
            source,
            w,
            h,
            settings: Box::new(settings),
        },
    )?;
    let o = s.doc.find_mut(id).expect("dodany");
    o.name = name;
    o.transform = Affine::translate((x, y)).as_coeffs();
    ensure_in_range(&s.doc, &[id])?;
    s.selection = vec![id];
    ok(PlaceResult {
        id,
        layer,
        pixels,
        size: [w, h],
        warnings,
    })
}

// ---------- image.set ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetParams {
    /// Obrazy; brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// Zmieniane pola: mode (threshold, ordered, atkinson, dither, stucki, jarvis, sierra,
    /// burkes, newsprint, grayscale, halftone, sketch, pulse, slice, depth, depth16), threshold 0–255, brightness i contrast −100…100,
    /// gamma 0,1–10, negative, mirror_x, mirror_y, pass_through, dpi (null = odstęp linii
    /// warstwy), sharpen 0–500 %, sharpen_radius (punkty lasera), equalize, black_point
    /// i white_point 0–255, curve ([[wejście, wyjście]…] 0–255), power_curve ([[zaczernienie
    /// %, moc %]…]), halftone {lpi, angle, shape: round|ellipse|diamond|line}, sketch
    /// {radius, strength}, pulse {cell, min} w mm, depth {relief mm, slices, rotate, follow_focus}
    /// dla trybów slice, depth i depth16. Przycięcie i maskę ustawiają image.crop i image.mask.
    settings: Map<String, Value>,
}

fn image_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SetParams = parse(p)?;
    if p.settings.contains_key("crop") || p.settings.contains_key("mask") {
        return Err(invalid(
            "przycięcie i maskę ustawiają polecenia image.crop i image.mask",
        ));
    }
    let ids = s.targets(&p.ids)?;
    if ids.is_empty() {
        return Err(invalid("zaznacz obraz albo podaj ids"));
    }
    check_unlocked(&s.doc, &ids, false)?;
    for id in &ids {
        let new = merged(image(&s.doc, *id)?.2, p.settings.clone())?;
        if let Some(Kind::Image { settings, .. }) = s.doc.find_mut(*id).map(|o| &mut o.kind) {
            **settings = new;
        }
    }
    ok(IdsResult { ids })
}

// ---------- image.crop ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CropParams {
    id: ObjectId,
    /// [x, y, szerokość, wysokość] w pikselach oryginału od lewego górnego rogu;
    /// brak = cały obraz.
    #[serde(default)]
    rect: Option<[u32; 4]>,
}

fn image_crop(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: CropParams = parse(p)?;
    let (_, source, old) = image(&s.doc, p.id)?;
    check_unlocked(&s.doc, &[p.id], true)?;
    let size = original(&s.doc, source)?;
    let full = [0, 0, size.0, size.1];
    let new = p.rect.unwrap_or(full);
    check_crop(new, size)?;
    let mask = match &old.mask {
        None => None,
        Some(m) => Some(bc_geom::parse_svg_path(&m.d).map_err(|e| invalid(e.to_string()))?),
    };
    let Some(o) = s.doc.find_mut(p.id) else {
        return Err(CmdError::new("not_found", "brak obrazu"));
    };
    let at = o.affine();
    let Kind::Image { w, h, settings, .. } = &mut o.kind else {
        return Err(invalid("to nie jest obraz"));
    };
    // piksele zostają na miejscu: przesuwa się tylko ramka
    let c = settings.crop.unwrap_or(full).map(f64::from);
    let n = new.map(f64::from);
    let (sx, sy) = (*w / c[2], *h / c[3]);
    let dx = if settings.mirror_x {
        (c[0] + c[2]) - (n[0] + n[2])
    } else {
        n[0] - c[0]
    } * sx;
    let dy = if settings.mirror_y {
        n[1] - c[1]
    } else {
        (c[1] + c[3]) - (n[1] + n[3])
    } * sy;
    (*w, *h) = (n[2] * sx, n[3] * sy);
    settings.crop = (new != full).then_some(new);
    if let (Some(mut path), Some(m)) = (mask, &mut settings.mask) {
        path.apply_affine(Affine::translate((-dx, -dy)));
        m.d = path.to_svg();
    }
    o.transform = (at * Affine::translate((dx, dy))).as_coeffs();
    ensure_in_range(&s.doc, &[p.id])?;
    ok(IdResult { id: p.id })
}

// ---------- image.mask ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MaskParams {
    id: ObjectId,
    /// Zamknięte kształty, które staną się maską (kilka = suma). Brak = zdjęcie maski:
    /// wraca jako ścieżka na obszar roboczy.
    #[serde(default)]
    mask_ids: Option<Vec<ObjectId>>,
    /// true = wypalaj na zewnątrz maski. Podane bez mask_ids zmienia tylko tę cechę.
    #[serde(default)]
    invert: Option<bool>,
    /// Zostaw kształt w projekcie, np. żeby potem wyciąć obrys.
    #[serde(default)]
    keep: bool,
}

/// Warstwa na ścieżki: pierwsza warstwa cięcia bez trybu Image.
pub(crate) fn shape_layer(doc: &Document) -> u8 {
    doc.layers
        .iter()
        .find(|l| l.role == LayerRole::Cut && l.mode != LayerMode::Image)
        .map_or(0, |l| l.index)
}

#[derive(Serialize, JsonSchema)]
struct MaskResult {
    id: ObjectId,
    /// Ścieżka po zdjętej masce.
    released: Option<ObjectId>,
}

/// Ścieżka obecnej maski wraca do dokumentu na warstwę kształtów, nad obrazem.
fn release(s: &mut Session, id: ObjectId, world: Affine) -> Result<Option<ObjectId>, CmdError> {
    let Some(Kind::Image { settings, .. }) = s.doc.find_mut(id).map(|o| &mut o.kind) else {
        return Ok(None);
    };
    let Some(m) = settings.mask.take() else {
        return Ok(None);
    };
    let mut path = bc_geom::parse_svg_path(&m.d).map_err(|e| invalid(e.to_string()))?;
    path.apply_affine(world);
    let layer = shape_layer(&s.doc);
    let mut at = place_of(&s.doc, &[id]);
    at.index += 1;
    Ok(insert_paths(s, at, layer, vec![path]).first().copied())
}

fn image_mask(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: MaskParams = parse(p)?;
    let (o, _, settings) = image(&s.doc, p.id)?;
    let has_mask = settings.mask.is_some();
    let world = s.doc.parent_affine(p.id).unwrap_or(Affine::IDENTITY) * o.affine();
    check_unlocked(&s.doc, &[p.id], false)?;
    let shapes = p.mask_ids.unwrap_or_default();
    if shapes.is_empty() {
        if !has_mask {
            return Err(invalid(
                "obraz nie ma maski — podaj mask_ids z zamkniętym kształtem",
            ));
        }
        if let Some(invert) = p.invert {
            if let Some(Kind::Image { settings, .. }) = s.doc.find_mut(p.id).map(|o| &mut o.kind) {
                if let Some(m) = &mut settings.mask {
                    m.invert = invert;
                }
            }
            return ok(MaskResult {
                id: p.id,
                released: None,
            });
        }
        let released = release(s, p.id, world)?;
        return ok(MaskResult { id: p.id, released });
    }
    let shapes = crate::builtin::top_most(&s.doc, s.targets(&Some(shapes))?);
    check_unlocked(&s.doc, &shapes, false)?;
    let mut paths = Vec::new();
    for id in &shapes {
        let path = world_path(&s.doc, *id)?;
        if !bc_geom::is_closed(&path) {
            return Err(invalid(format!(
                "maska wymaga zamkniętych kształtów (obiekt {id} jest otwarty)"
            )));
        }
        paths.push(path);
    }
    if paths.len() > 1 {
        paths = ops::boolean(&paths, &[], BoolOp::Union).map_err(geom)?;
    }
    let mut path = bc_geom::BezPath::new();
    for q in &paths {
        path.extend(q.elements().iter().copied());
    }
    if world.determinant().abs() < 1e-18 {
        return Err(invalid("obraz ma zerową powierzchnię"));
    }
    path.apply_affine(world.inverse());
    let released = release(s, p.id, world)?;
    if !p.keep {
        for id in &shapes {
            s.doc.remove(*id)?;
        }
    }
    let mask = ImageMask {
        d: path.to_svg(),
        invert: p.invert.unwrap_or(false),
    };
    if let Some(Kind::Image { settings, .. }) = s.doc.find_mut(p.id).map(|o| &mut o.kind) {
        settings.mask = Some(mask);
        settings.validate().map_err(invalid)?;
    }
    s.selection = vec![p.id];
    ok(MaskResult { id: p.id, released })
}

// ---------- image.export ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportParams {
    id: ObjectId,
    /// Plik docelowy: .png, .jpg, .bmp albo .tif.
    path: String,
}

#[derive(Serialize, JsonSchema)]
struct ExportResult {
    path: String,
    /// Rozmiar zapisanej bitmapy (jeden piksel = jeden punkt lasera).
    pixels: [u32; 2],
    dpi: f64,
}

fn image_export(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ExportParams = parse(p)?;
    let path = std::path::Path::new(&p.path);
    let f = path
        .extension()
        .and_then(|e| OutFormat::from_ext(&e.to_string_lossy()))
        .ok_or_else(|| invalid("rozszerzenie pliku: png, jpg, bmp albo tif"))?;
    let r = on_laser_grid(s, p.id, None)?;
    // bitmapa jest w całości w pamięci, więc limit jest niższy niż dla siatki zadania
    if u64::from(r.cols()) * u64::from(r.rows()) > bc_image::MAX_PIXELS {
        return Err(invalid(format!(
            "bitmapa {} × {} px przekracza limit — zmniejsz DPI obrazu",
            r.cols(),
            r.rows()
        )));
    }
    let dpi = 25.4 / r.grid().px;
    let bytes = bc_image::encode(&r.render(), r.cols(), r.rows(), dpi, f).map_err(image_err)?;
    std::fs::write(path, bytes)
        .map_err(|e| CmdError::new("failed", format!("{}: {e}", path.display())))?;
    ok(ExportResult {
        pixels: [r.cols(), r.rows()],
        dpi,
        path: p.path,
    })
}

// ---------- image.preview ----------

fn d_tile() -> u32 {
    512
}

fn d_zoom() -> u32 {
    1
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewParams {
    id: ObjectId,
    /// Fragment siatki lasera: lewy górny róg i rozmiar w punktach.
    #[serde(default)]
    x: u32,
    #[serde(default)]
    y: u32,
    #[serde(default = "d_tile")]
    w: u32,
    #[serde(default = "d_tile")]
    h: u32,
    /// Powiększenie: punkt lasera = zoom × zoom px (1–64); 0 = cały obraz zmniejszony do w × h.
    #[serde(default = "d_zoom")]
    zoom: u32,
    /// Średnica plamki w mm; 0 = same piksele siatki.
    #[serde(default)]
    spot: f64,
    /// Ustawienia do wypróbowania bez zmiany dokumentu (pola jak w image.set).
    #[serde(default)]
    settings: Option<Map<String, Value>>,
}

#[derive(Serialize, JsonSchema)]
struct PreviewResult {
    /// Kolumny i wiersze siatki lasera.
    grid: [u32; 2],
    /// Pokazany fragment siatki: x, y, szerokość, wysokość.
    tile: [u32; 4],
    /// Rozmiar PNG w pikselach.
    size: [u32; 2],
    dpi: f64,
    /// Punkt lasera w mm: wzdłuż linii i odstęp linii.
    pitch: [f64; 2],
    /// Rogi całej siatki na obszarze roboczym, mm: lewy dolny, prawy dolny, prawy górny,
    /// lewy górny (w układzie linii skanowania).
    corners: [[f64; 2]; 4],
    /// Średnia moc wiązki w pokazanym fragmencie, 0–1 (dithery: udział punktów z wiązką).
    burned: f64,
    /// Obraz w układzie linii skanowania; czarne = wiązka (base64).
    png: String,
}

fn image_preview(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PreviewParams = parse(p)?;
    if p.zoom > 64 || p.w == 0 || p.h == 0 {
        return Err(invalid("zoom: 0–64, w i h ≥ 1"));
    }
    if p.w.max(p.h).saturating_mul(p.zoom.max(1)) > MAX_TILE {
        return Err(invalid(format!(
            "kafelek po powiększeniu: do {MAX_TILE} px"
        )));
    }
    if !(0.0..=10.0).contains(&p.spot) {
        return Err(invalid("spot: 0–10 mm"));
    }
    let settings = match p.settings {
        None => None,
        Some(patch) => Some(merged(image(&s.doc, p.id)?.2, patch)?),
    };
    let r = on_laser_grid(s, p.id, settings)?;
    let (cols, rows) = (r.cols(), r.rows());
    let (raw, out, tile) = if p.zoom == 0 {
        let t = r.thumbnail(p.w.min(p.h));
        (t.px.clone(), t, [0, 0, cols, rows])
    } else {
        // fragment za krawędzią przesuwa się do ostatniego punktu siatki
        let (x, y) = (p.x.min(cols - 1), p.y.min(rows - 1));
        let t = r.tile(x, y, p.w, p.h);
        let at = [x, y, t.w, t.h];
        let out = if p.zoom == 1 && p.spot == 0.0 {
            bc_image::Tile {
                w: t.w,
                h: t.h,
                px: t.px.clone(),
            }
        } else {
            r.spot_tile(x, y, t.w, t.h, p.zoom, p.spot)
        };
        (t.px, out, at)
    };
    let sum: u64 = raw.iter().map(|&v| u64::from(255 - v)).sum();
    let dpi = 25.4 / r.grid().px;
    let png = bc_image::encode(&out.px, out.w, out.h, dpi, OutFormat::Png).map_err(image_err)?;
    ok(PreviewResult {
        grid: [cols, rows],
        tile,
        size: [out.w, out.h],
        dpi,
        pitch: [r.grid().px, r.grid().py],
        corners: r.corners().map(|q| [q.x, q.y]),
        burned: sum as f64 / (255.0 * raw.len().max(1) as f64),
        png: B64.encode(png),
    })
}

// ---------- image.info ----------

#[derive(Serialize, JsonSchema)]
struct InfoResult {
    id: ObjectId,
    name: Option<String>,
    layer: u8,
    /// Rozmiar oryginału w pikselach.
    pixels: [u32; 2],
    /// Bity na próbkę: 8 albo 16.
    bits: u8,
    /// Rozmiar danych w projekcie, bajty.
    bytes: usize,
    /// Szerokość i wysokość obiektu przed transformacją, mm.
    size: [f64; 2],
    settings: ImageSettings,
}

fn image_info(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct P {
        id: ObjectId,
    }
    let p: P = parse(p)?;
    let (o, source, settings) = image(&s.doc, p.id)?;
    let (w, h, bits) = original(&s.doc, source)?;
    let size = match o.kind {
        Kind::Image { w, h, .. } => [w, h],
        _ => [0.0; 2],
    };
    ok(InfoResult {
        id: p.id,
        name: o.name.clone(),
        layer: o.layer,
        pixels: [w, h],
        bits,
        bytes: s.doc.images.get(source).map_or(0, |d| d.len()),
        size,
        settings: settings.clone(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct InfoParams {
    id: ObjectId,
}

// ---------- plan.preview ----------

/// Przetworzony obraz do okna Podgląd.
#[derive(Serialize, JsonSchema)]
pub(crate) struct PlanImage {
    object: ObjectId,
    layer: u8,
    /// Rogi w układzie dokumentu: lewy dolny, prawy dolny, prawy górny, lewy górny.
    corners: [[f64; 2]; 4],
    /// Kolumny i wiersze siatki lasera.
    grid: [u32; 2],
    /// Rozmiar miniatury w pikselach.
    size: [u32; 2],
    /// Miniatura PNG (base64), czarne = wiązka.
    png: String,
}

/// Miniatury obrazów, które wypala zadanie.
pub(crate) fn plan_images(s: &Session, selection_only: bool) -> Result<Vec<PlanImage>, CmdError> {
    let leaves = if selection_only {
        let mut v = Vec::new();
        for id in crate::builtin::top_most(&s.doc, s.selection.clone()) {
            v.extend(s.doc.leaves_of(id)?);
        }
        v
    } else {
        s.doc.world_leaves()?
    };
    // te same miejsca co w planie zadania
    let fix = s
        .plan_options()
        .transform
        .unwrap_or(bc_geom::Affine::IDENTITY);
    let mut out = Vec::new();
    for (o, a) in leaves {
        let a = fix * a;
        let Kind::Image {
            source,
            w,
            h,
            settings,
        } = &o.kind
        else {
            continue;
        };
        let l = s.doc.layer(o.layer)?;
        let Some(data) = s.doc.images.get(source) else {
            continue; // brak danych zgłasza ostrzeżenie planera
        };
        if o.helper || !l.output || l.mode != LayerMode::Image {
            continue;
        }
        let place = bc_image::Placement {
            w: *w,
            h: *h,
            affine: a,
        };
        let r = bc_image::raster(
            source,
            data,
            settings,
            &place,
            l.params.interval,
            l.params.scan_angle,
        )
        .map_err(image_err)?;
        let t = r.thumbnail(1024);
        let png = bc_image::encode(&t.px, t.w, t.h, 96.0, OutFormat::Png).map_err(image_err)?;
        out.push(PlanImage {
            object: o.id,
            layer: o.layer,
            corners: r.corners().map(|q| [q.x, q.y]),
            grid: [r.cols(), r.rows()],
            size: [t.w, t.h],
            png: B64.encode(png),
        });
    }
    Ok(out)
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<PlaceParams, PlaceResult>(r, "image.place", "Wstaw obraz", "Wstawia obraz (PNG, JPG, BMP, GIF, TIFF 8/16 bit, WebP, HEIC) w podanym miejscu i rozmiarze na warstwę w trybie Image. Dane są zapisywane w projekcie, a ustawienia nie zmieniają oryginału.", Design, true, &["REQ-02-017", "REQ-15-035", "REQ-07-007", "REQ-02-103"], image_place);
    add::<SetParams, IdsResult>(r, "image.set", "Ustawienia obrazu", "Zmienia przetwarzanie obrazu: tryb (dithery, próg, Grayscale, Halftone, Sketch, Pulse, Slice, Depth map 8 i 16 bitów), jasność, kontrast, gamma, krzywe, progi czerni i bieli, ostrzenie, wyrównanie histogramu, negatyw, lustro, DPI, pass-through.", Design, true, &["REQ-02-017", "REQ-06-001", "REQ-06-002", "REQ-06-003", "REQ-06-004", "REQ-06-005", "REQ-06-006", "REQ-06-007", "REQ-06-008", "REQ-06-009", "REQ-06-010", "REQ-06-011", "REQ-06-012", "REQ-06-013", "REQ-06-014", "REQ-06-015", "REQ-06-016", "REQ-06-017", "REQ-06-018", "REQ-06-019", "REQ-06-020", "REQ-06-021", "REQ-06-022", "REQ-06-023", "REQ-06-024", "REQ-06-025", "REQ-06-026", "REQ-06-027", "REQ-06-028"], image_set);
    add::<CropParams, IdResult>(r, "image.crop", "Przytnij obraz", "Przycina obraz do prostokąta w pikselach oryginału; piksele zostają na miejscu. Bez rect przywraca cały obraz.", Design, true, &["REQ-06-029", "REQ-02-017"], image_crop);
    add::<MaskParams, MaskResult>(r, "image.mask", "Maska obrazu", "Zamienia zamknięte kształty w maskę obrazu (wypalane jest wnętrze, z invert zewnętrze). Z keep kształt zostaje też w projekcie. Bez mask_ids zdejmuje maskę i oddaje kształt.", Design, true, &["REQ-02-017", "REQ-06-030"], image_mask);
    add::<ExportParams, ExportResult>(r, "image.export", "Zapisz przetworzoną bitmapę", "Zapisuje obraz po przetworzeniu na siatkę lasera (PNG, JPG, BMP, TIFF) — piksel pliku to punkt lasera, w układzie linii skanowania.", Design, false, &["REQ-06-041", "REQ-02-104"], image_export);
    add::<PreviewParams, PreviewResult>(r, "image.preview", "Podgląd ditheru 1:1", "Fragment obrazu po przetworzeniu: dokładnie te punkty, które wypali zadanie, z DPI siatki i śladem plamki. settings pozwala wypróbować zmianę bez zapisywania jej.", Read, false, &["REQ-06-042", "REQ-16-002"], image_preview);
    add::<InfoParams, InfoResult>(
        r,
        "image.info",
        "Dane obrazu",
        "Rozmiar oryginału, głębia bitowa i ustawienia obrazu.",
        Read,
        false,
        &["REQ-02-017", "REQ-02-101"],
        image_info,
    );
}
