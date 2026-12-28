//! Obrazy zaawansowane jako polecenia (M4.3, ADR 0018): kalibracja rozmiaru, trasowanie,
//! bitmapa z zaznaczenia i symulacja wypalenia.

use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use bc_doc::{Document, ImageMode, ImageSettings, Kind, ObjectId};
use bc_geom::{Affine, Rect};
use bc_image::{Decoded, OutFormat, Placement, TraceOptions, Traced};
use bc_io::image_file;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::builtin::{ensure_in_range, finite, positive, top_most};
use crate::edit::{add, apply_world, check_unlocked, insert_paths, invalid, place_of, pt};
use crate::files::io_err;
use crate::images::{image, image_err, image_place, shape_layer};
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

// ---------- image.calibrate ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CalibrateParams {
    id: ObjectId,
    /// Dwa punkty na obrazie, w mm obszaru roboczego: [[x1, y1], [x2, y2]].
    from: [[f64; 2]; 2],
    /// Prawdziwa odległość między nimi, mm; pierwszy punkt zostaje na miejscu.
    #[serde(default)]
    distance: Option<f64>,
    /// Zamiast distance: gdzie te punkty mają się znaleźć (skala, obrót i przesunięcie).
    #[serde(default)]
    to: Option<[[f64; 2]; 2]>,
}

#[derive(Serialize, JsonSchema)]
struct CalibrateResult {
    id: ObjectId,
    /// Ile razy obraz został powiększony.
    scale: f64,
    /// Obrót w stopniach.
    rotate: f64,
}

fn image_calibrate(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: CalibrateParams = parse(p)?;
    image(&s.doc, p.id)?;
    check_unlocked(&s.doc, &[p.id], true)?;
    let (a, b) = (pt(p.from[0])?, pt(p.from[1])?);
    let v = b - a;
    if v.hypot() < 1e-3 {
        return Err(invalid("wskaż dwa różne punkty obrazu"));
    }
    let (at, to) = match (p.distance, p.to) {
        (Some(d), None) => (a, v * (positive("distance", d)? / v.hypot())),
        (None, Some([c, d])) => {
            let (c, d) = (pt(c)?, pt(d)?);
            if (d - c).hypot() < 1e-3 {
                return Err(invalid("punkty docelowe muszą być różne"));
            }
            (c, d - c)
        }
        _ => return Err(invalid("podaj dokładnie jedno z: distance, to")),
    };
    let (scale, turn) = (to.hypot() / v.hypot(), v.cross(to).atan2(v.dot(to)));
    let t = Affine::translate(at.to_vec2())
        * Affine::rotate(turn)
        * Affine::scale(scale)
        * Affine::translate(-a.to_vec2());
    apply_world(&mut s.doc, p.id, t);
    ensure_in_range(&s.doc, &[p.id])?;
    ok(CalibrateResult {
        id: p.id,
        scale,
        rotate: turn.to_degrees(),
    })
}

// ---------- trasowanie ----------

/// Obraz do trasowania: piksele, ustawienia z maską w pikselach i przejście od pikseli
/// przyciętego obrazu do układu obiektu.
struct Source {
    data: Arc<Decoded>,
    settings: ImageSettings,
    to_local: Affine,
}

fn source(
    data: Arc<Decoded>,
    settings: &ImageSettings,
    w: f64,
    h: f64,
) -> Result<Source, CmdError> {
    let [_, _, cw, ch] = settings.crop.unwrap_or([0, 0, data.width, data.height]);
    let (cw, ch) = (f64::from(cw), f64::from(ch));
    let mut settings = settings.clone();
    if let Some(m) = &mut settings.mask {
        let mut p = bc_geom::parse_svg_path(&m.d).map_err(invalid)?;
        p.apply_affine(Affine::scale_non_uniform(cw / w, ch / h));
        m.d = p.to_svg();
    }
    Ok(Source {
        data,
        settings,
        to_local: Affine::new([w / cw, 0.0, 0.0, -h / ch, 0.0, h]),
    })
}

/// Obraz z dokumentu i jego położenie w świecie.
fn source_of(s: &Session, id: ObjectId) -> Result<(Source, Affine), CmdError> {
    let (o, name, settings) = image(&s.doc, id)?;
    let data = s
        .doc
        .images
        .get(name)
        .ok_or_else(|| image_err(bc_image::ImageError::Missing(name.into())))?;
    let d = bc_image::decode_cached(name, data).map_err(image_err)?;
    let Kind::Image { w, h, .. } = o.kind else {
        return Err(invalid("to nie jest obraz"));
    };
    let world = s.doc.parent_affine(id).unwrap_or(Affine::IDENTITY) * o.affine();
    Ok((source(d, settings, w, h)?, world))
}

/// Obraz z pliku: rozmiar wg DPI albo podanej szerokości.
fn source_file(path: &Path, width: Option<f64>, dpi: Option<f64>) -> Result<Source, CmdError> {
    let data = std::fs::read(path)
        .map_err(|e| CmdError::new("failed", format!("{}: {e}", path.display())))?;
    let e = bc_image::embed(&data).map_err(image_err)?;
    let d = bc_image::decode(&e.data).map_err(image_err)?;
    let dpi = match dpi {
        Some(d) => [positive("dpi", d)?; 2],
        None => e.dpi.unwrap_or([image_file::DEFAULT_DPI; 2]),
    };
    let (mut w, mut h) = (
        f64::from(e.width) * 25.4 / dpi[0],
        f64::from(e.height) * 25.4 / dpi[1],
    );
    if let Some(v) = width {
        (w, h) = (positive("width", v)?, h * v / w);
    }
    source(Arc::new(d), &ImageSettings::default(), w, h)
}

fn run(src: &Source, o: &TraceOptions) -> Result<Traced, CmdError> {
    let t = bc_image::trace(&src.data, &src.settings, o).map_err(image_err)?;
    if !t.path.elements().is_empty() && !bc_geom::within_limits(&t.path) {
        return Err(invalid(
            "za dużo szczegółów — zwiększ ignore albo optimize, wygładź obraz",
        ));
    }
    Ok(t)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TraceParams {
    /// Obraz z projektu; bez id i path — zaznaczony obraz.
    #[serde(default)]
    id: Option<ObjectId>,
    /// Plik obrazu zamiast obiektu z projektu.
    #[serde(default)]
    path: Option<String>,
    /// Z path: lewy dolny róg w mm.
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    /// Z path: szerokość obrazu w mm (domyślnie wg DPI pliku).
    #[serde(default)]
    width: Option<f64>,
    /// Czy zostawić obraz: domyślnie tak dla obrazu z projektu, nie dla pliku.
    #[serde(default)]
    keep_image: Option<bool>,
    /// Warstwa ścieżek; domyślnie pierwsza warstwa cięcia bez trybu Image.
    #[serde(default)]
    layer: Option<u8>,
    #[serde(default)]
    options: TraceOptions,
}

#[derive(Serialize, JsonSchema)]
struct TraceResult {
    /// Ścieżka wyniku; pusta lista = nic nie spełnia warunków.
    ids: Vec<ObjectId>,
    layer: u8,
    contours: usize,
    nodes: usize,
    warnings: Vec<String>,
}

fn reduced_note(t: &Traced) -> Vec<String> {
    if t.reduced > 1.0 {
        vec![format!(
            "obraz trasowany po pomniejszeniu {:.1} razy",
            t.reduced
        )]
    } else {
        Vec::new()
    }
}

fn selected_image(s: &Session, id: Option<ObjectId>) -> Result<ObjectId, CmdError> {
    id.or_else(|| {
        s.selection
            .iter()
            .copied()
            .find(|id| image(&s.doc, *id).is_ok())
    })
    .ok_or_else(|| invalid("zaznacz obraz albo podaj id lub path"))
}

fn image_trace(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let mut p: TraceParams = parse(p)?;
    p.options.validate().map_err(invalid)?;
    let (x, y) = (finite("x", p.x)?, finite("y", p.y)?);
    let layer = match p.layer {
        Some(l) => s.doc.layer(l)?.index,
        None => shape_layer(&s.doc),
    };
    if let (Some(path), Some(true)) = (&p.path, p.keep_image) {
        let mut args = json!({"path": path, "x": x, "y": y});
        if let Some(w) = p.width {
            args["width"] = json!(w);
        }
        let placed = image_place(s, args)?;
        p.id = placed["id"].as_u64();
        p.path = None;
    }
    let (src, world, id) = match (&p.path, p.id) {
        (Some(_), Some(_)) => return Err(invalid("podaj id albo path, nie oba")),
        (Some(path), None) => (
            source_file(Path::new(path), p.width, None)?,
            Affine::translate((x, y)),
            None,
        ),
        (None, id) => {
            let id = selected_image(s, id)?;
            let (src, world) = source_of(s, id)?;
            (src, world, Some(id))
        }
    };
    let t = run(&src, &p.options)?;
    let mut path = t.path.clone();
    path.apply_affine(world * src.to_local);
    let ids = match id {
        Some(id) => {
            // nad obrazem, w tym samym kontenerze
            let mut at = place_of(&s.doc, &[id]);
            at.index += 1;
            insert_paths(s, at, layer, vec![path])
        }
        None if path.elements().is_empty() => Vec::new(),
        None => vec![s.doc.add(layer, Kind::Path { d: path.to_svg() })?],
    };
    if let (Some(id), Some(false), false) = (id, p.keep_image, ids.is_empty()) {
        check_unlocked(&s.doc, &[id], false)?;
        s.doc.remove(id)?;
    }
    ensure_in_range(&s.doc, &ids)?;
    if !ids.is_empty() {
        s.selection = ids.clone();
    }
    let mut warnings = reduced_note(&t);
    if ids.is_empty() {
        warnings.push("nic do trasowania przy tych ustawieniach — zmień próg".into());
    }
    ok(TraceResult {
        ids,
        layer,
        contours: t.contours,
        nodes: t.nodes,
        warnings,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TracePreviewParams {
    /// Brak = zaznaczony obraz.
    #[serde(default)]
    id: Option<ObjectId>,
    #[serde(default)]
    options: TraceOptions,
}

#[derive(Serialize, JsonSchema)]
struct TracePreviewResult {
    /// Rozmiar przyciętego obrazu w pikselach — układ ścieżki `d` (y w dół).
    size: [u32; 2],
    /// Ścieżka SVG.
    d: String,
    contours: usize,
    nodes: usize,
    /// Obraz po korektach, dłuższy bok do 1024 px (PNG, base64).
    png: String,
    warnings: Vec<String>,
}

fn image_trace_preview(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: TracePreviewParams = parse(p)?;
    p.options.validate().map_err(invalid)?;
    let id = selected_image(s, p.id)?;
    let (src, _) = source_of(s, id)?;
    let t = run(&src, &p.options)?;
    let (_, name, _) = image(&s.doc, id)?;
    let data = s.doc.images.get(name).expect("sprawdzone w source_of");
    let [w, h] = t.size.map(f64::from);
    let place = Placement {
        w,
        h,
        affine: Affine::IDENTITY,
    };
    let step = (w.max(h) / 1024.0).max(1.0);
    let v = bc_image::view(name, data, &src.settings, &place, step).map_err(image_err)?;
    let png = bc_image::encode(&v.render(), v.cols(), v.rows(), 96.0, OutFormat::Png)
        .map_err(image_err)?;
    ok(TracePreviewResult {
        size: t.size,
        d: t.path.to_svg(),
        contours: t.contours,
        nodes: t.nodes,
        png: B64.encode(png),
        warnings: reduced_note(&t),
    })
}

// ---------- image.trace_files ----------

#[derive(Deserialize, JsonSchema, Clone, Copy, Default)]
#[serde(rename_all = "lowercase")]
enum TraceFormat {
    #[default]
    Svg,
    Dxf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TraceFilesParams {
    /// Pliki obrazów.
    files: Vec<String>,
    /// Folder wyników; powstanie, jeśli go nie ma.
    folder: String,
    #[serde(default)]
    format: TraceFormat,
    /// Rozdzielczość zamiast zapisanej w plikach.
    #[serde(default)]
    dpi: Option<f64>,
    /// Nadpisz istniejące pliki wyników.
    #[serde(default)]
    overwrite: bool,
    #[serde(default)]
    options: TraceOptions,
}

#[derive(Serialize, JsonSchema)]
struct TracedFile {
    input: String,
    output: Option<String>,
    contours: usize,
    nodes: usize,
    error: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct TraceFilesResult {
    /// Liczba zapisanych plików.
    done: usize,
    files: Vec<TracedFile>,
}

fn image_trace_files(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: TraceFilesParams = parse(p)?;
    p.options.validate().map_err(invalid)?;
    if p.files.is_empty() {
        return Err(invalid("podaj co najmniej jeden plik"));
    }
    let folder = Path::new(&p.folder);
    std::fs::create_dir_all(folder)
        .map_err(|e| CmdError::new("failed", format!("{}: {e}", folder.display())))?;
    let (ext, format) = match p.format {
        TraceFormat::Svg => ("svg", bc_io::ExportFormat::Svg),
        TraceFormat::Dxf => ("dxf", bc_io::ExportFormat::Dxf2007),
    };
    let mut used = std::collections::HashSet::new();
    let mut files = Vec::new();
    for (i, input) in p.files.iter().enumerate() {
        s.tick(i, p.files.len())?;
        let path = Path::new(input);
        let stem = path
            .file_stem()
            .map_or("obraz".into(), |n| n.to_string_lossy().into_owned());
        // a.png i a.jpg w jednej liście to dwa różne wyniki
        let mut name = format!("{stem}.{ext}");
        let mut n = 2;
        while !used.insert(name.to_lowercase()) {
            name = format!("{stem}-{n}.{ext}");
            n += 1;
        }
        let out = folder.join(name);
        let one = || -> Result<Traced, CmdError> {
            if !p.overwrite && out.exists() {
                return Err(invalid(format!("plik {} już istnieje", out.display())));
            }
            let src = source_file(path, None, p.dpi)?;
            let t = run(&src, &p.options)?;
            if t.path.elements().is_empty() {
                return Err(invalid("nic do trasowania przy tych ustawieniach"));
            }
            let mut d = Document::new(&stem);
            let mut path = t.path.clone();
            path.apply_affine(src.to_local);
            d.add(0, Kind::Path { d: path.to_svg() })?;
            let b = bc_io::export(&d, format, &Default::default()).map_err(io_err)?;
            std::fs::write(&out, b)
                .map_err(|e| CmdError::new("failed", format!("{}: {e}", out.display())))?;
            Ok(t)
        };
        files.push(match one() {
            Ok(t) => TracedFile {
                input: input.clone(),
                output: Some(out.to_string_lossy().into_owned()),
                contours: t.contours,
                nodes: t.nodes,
                error: None,
            },
            Err(e) => TracedFile {
                input: input.clone(),
                output: None,
                contours: 0,
                nodes: 0,
                error: Some(e.message),
            },
        });
    }
    ok(TraceFilesResult {
        done: files.iter().filter(|f| f.output.is_some()).count(),
        files,
    })
}

// ---------- image.from_selection ----------

fn d_dpi() -> f64 {
    254.0
}

fn d_line() -> f64 {
    0.1
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FromSelectionParams {
    /// Brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// Rozdzielczość bitmapy, 10–2540.
    #[serde(default = "d_dpi")]
    dpi: f64,
    /// Szerokość kreski ścieżek otwartych, mm.
    #[serde(default = "d_line")]
    line_width: f64,
    /// Zostaw oryginalne obiekty.
    #[serde(default)]
    keep: bool,
}

#[derive(Serialize, JsonSchema)]
struct FromSelectionResult {
    id: ObjectId,
    layer: u8,
    pixels: [u32; 2],
    size: [f64; 2],
}

fn image_from_selection(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: FromSelectionParams = parse(p)?;
    let ids = top_most(&s.doc, s.targets(&p.ids)?);
    if ids.is_empty() {
        return Err(invalid("zaznacz obiekty albo podaj ids"));
    }
    if !(10.0..=2540.0).contains(&p.dpi) {
        return Err(invalid("DPI: 10–2540"));
    }
    if !(0.01..=100.0).contains(&p.line_width) {
        return Err(invalid("line_width: 0,01–100 mm"));
    }
    if !p.keep {
        check_unlocked(&s.doc, &ids, false)?;
    }
    let mut area: Option<Rect> = None;
    for id in &ids {
        if let Some(b) = s.doc.bbox_of(*id)? {
            area = Some(area.map_or(b, |a| a.union(b)));
        }
    }
    let Some(area) = area else {
        return Err(invalid("zaznaczenie nie ma geometrii"));
    };
    let area = area.inflate(p.line_width / 2.0, p.line_width / 2.0);
    let b = bc_sim::rasterize(&s.doc, &ids, area, p.dpi, p.line_width)
        .map_err(|e| invalid(e.to_string()))?;
    let png = bc_image::encode(&b.px, b.w, b.h, p.dpi, OutFormat::Png).map_err(image_err)?;
    let source = s.doc.add_image(png.into())?;
    let layer = image_file::image_layer(&mut s.doc).map_err(io_err)?;
    let mm = 25.4 / p.dpi;
    let (w, h) = (f64::from(b.w) * mm, f64::from(b.h) * mm);
    let id = s.doc.add(
        layer,
        Kind::Image {
            source,
            w,
            h,
            settings: Box::new(ImageSettings {
                // same kształty: ostre krawędzie zamiast ziarna na brzegach
                mode: if b.shades {
                    ImageMode::default()
                } else {
                    ImageMode::Threshold
                },
                ..Default::default()
            }),
        },
    )?;
    let o = s.doc.find_mut(id).expect("dodany");
    o.transform = Affine::translate((area.x0, area.y1 - h)).as_coeffs();
    if !p.keep {
        for id in &ids {
            s.doc.remove(*id)?;
        }
    }
    s.selection = vec![id];
    ok(FromSelectionResult {
        id,
        layer,
        pixels: [b.w, b.h],
        size: [w, h],
    })
}

// ---------- plan.burn ----------

fn d_size() -> u32 {
    1024
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BurnParams {
    /// Tylko zaznaczone obiekty.
    #[serde(default)]
    selection_only: bool,
    /// [x0, y0, x1, y1] w mm; domyślnie obszar zadania z marginesem.
    #[serde(default)]
    bbox: Option<[f64; 4]>,
    /// Dłuższy bok obrazu w pikselach, 16–4096.
    #[serde(default = "d_size")]
    max_size: u32,
    /// Laser i materiał.
    #[serde(default)]
    laser: bc_sim::BurnOptions,
}

#[derive(Serialize, JsonSchema)]
struct BurnResult {
    /// Obraz PNG (base64); kolory są umowne.
    png: String,
    size: [u32; 2],
    bbox: [f64; 4],
    /// Energia zadania, J.
    energy: f64,
    /// Największa dawka, J/mm².
    max_dose: f64,
    /// Granice modelu.
    note: &'static str,
}

fn plan_burn(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: BurnParams = parse(p)?;
    p.laser.validate().map_err(invalid)?;
    if !(16..=4096).contains(&p.max_size) {
        return Err(invalid("max_size: 16–4096"));
    }
    let job = crate::plan::run_plan(
        s,
        &crate::plan::PlanJobParams {
            selection_only: p.selection_only,
            ..Default::default()
        },
    )?;
    let area = match (p.bbox, job.stats().bbox) {
        (Some([x0, y0, x1, y1]), _) => Rect::new(x0, y0, x1, y1),
        (None, Some([x0, y0, x1, y1])) => {
            let m = ((x1 - x0).max(y1 - y0) * 0.03).max(2.0);
            Rect::new(x0 - m, y0 - m, x1 + m, y1 + m)
        }
        (None, None) => return Err(invalid("zadanie jest puste — nie ma czego symulować")),
    };
    let opt = bc_sim::PreviewOptions {
        bbox: Some(area),
        max_size: p.max_size,
        show_workspace: false,
    };
    let (img, stats) =
        bc_sim::render_burn(&s.doc, &job, &opt, &p.laser).map_err(|e| invalid(e.to_string()))?;
    ok(BurnResult {
        png: B64.encode(&img.png),
        size: [img.width, img.height],
        bbox: [img.bbox.x0, img.bbox.y0, img.bbox.x1, img.bbox.y1],
        energy: stats.energy,
        max_dose: stats.max_dose,
        note: bc_sim::BURN_NOTE,
    })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<CalibrateParams, CalibrateResult>(r, "image.calibrate", "Kalibruj rozmiar obrazu", "Skaluje obraz tak, żeby dwa wskazane punkty miały podaną odległość (distance) albo trafiły w podane miejsca (to).", Design, true, &["REQ-06-032"], image_calibrate);
    add::<TraceParams, TraceResult>(r, "image.trace", "Trasuj obraz", "Zamienia obraz (id, zaznaczenie albo plik path) na ścieżkę: obrys ciemnych pól albo linię środkową kresek. Działa na obrazie po korektach, z przycięciem i maską.", Design, true, &["REQ-06-033", "REQ-06-034", "REQ-06-035", "REQ-06-036", "REQ-06-037", "REQ-06-038", "REQ-15-036"], image_trace);
    add::<TracePreviewParams, TracePreviewResult>(r, "image.trace_preview", "Podgląd trasowania", "Wynik trasowania bez zmiany projektu: ścieżka w pikselach obrazu, liczba konturów i węzłów.", Read, false, &["REQ-06-033", "REQ-06-035"], image_trace_preview);
    add::<TraceFilesParams, TraceFilesResult>(r, "image.trace_files", "Trasuj wiele plików", "Trasuje listę obrazów i zapisuje każdy jako SVG albo DXF w podanym folderze. Projekt się nie zmienia, a błąd jednego pliku nie przerywa pozostałych.", Design, false, &["REQ-06-039"], image_trace_files);
    add::<FromSelectionParams, FromSelectionResult>(r, "image.from_selection", "Zamień zaznaczenie na bitmapę", "Rysuje zaznaczone obiekty na jednym obrazie: kształty zamknięte wypełnione, otwarte kreską o podanej szerokości, obrazy po korektach.", Design, true, &["REQ-06-040"], image_from_selection);
    add::<BurnParams, BurnResult>(r, "plan.burn", "Symulacja wypalenia", "Przybliżony wygląd po wypaleniu: energia zadania rozłożona plamką lasera i ciepłem. Do porównywania ustawień, nie do przewidywania koloru.", Read, false, &["REQ-09-007"], plan_burn);
}
