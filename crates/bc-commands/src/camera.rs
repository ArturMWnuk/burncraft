//! Kamery: źródła, kalibracja, wyrównanie, przechwycenie i nakładka (M5.1, ADR 0022).
//!
//! Klatki czytają osobne wątki (`bc_camera::stream`). Polecenie czeka na klatkę po zwolnieniu
//! blokady kamer, a host może otworzyć kamerę wcześniej, poza blokadą rdzenia ([`prepare`]).

use std::collections::BTreeMap;

use base64::Engine;
use bc_camera::align::{undistort, AlignMethod, Alignment, Bed, Mosaic, Rgba};
use bc_camera::config::{Camera, Control, Marker, OverlayLook, Setting, Settings, Source, Targets};
use bc_camera::detect::{find_pattern, tags, Pattern, PatternKind, FAMILY};
use bc_camera::frame::Frame;
use bc_camera::lens::{calibrate, Lens, LensModel, Quality};
pub use bc_camera::rig::RigHandle;
use bc_camera::rig::{lock, Scan};
use bc_camera::stream::FIRST_FRAME;
use bc_camera::usb::UsbCamera;
use bc_camera::CameraError;
use bc_codes::Symbology;
use bc_doc::{Document, Kind, ObjectId};
use bc_geom::{Affine, BezPath, Point};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::builtin::{created, default_layer, ensure_in_range, finite};
use crate::codes::{add_marker, fill_layer};
use crate::edit::{add, invalid};
use crate::text::some;
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

/// Czekanie na klatkę z kamery, która już jest otwarta.
const NEXT_FRAME: std::time::Duration = std::time::Duration::from_secs(3);
const DEFAULT_SIDE: u32 = 1600;

impl From<CameraError> for CmdError {
    fn from(e: CameraError) -> Self {
        let code = match e {
            CameraError::Invalid(_) => "invalid_params",
            CameraError::NotFound(_) => "not_found",
            CameraError::Source(_) | CameraError::Image(_) => "failed",
        };
        CmdError::new(code, e.to_string())
    }
}

// ---------- klatki ----------

/// Nowe klatki wskazanych kamer. Prośby idą do wszystkich naraz, więc czeka się raz.
fn frames(s: &Session, names: &[String]) -> Result<Vec<(String, Frame)>, CmdError> {
    let grabs = {
        let mut rig = lock(&s.cameras);
        names
            .iter()
            .map(|n| {
                let t = if rig.is_open(n) {
                    NEXT_FRAME
                } else {
                    FIRST_FRAME
                };
                Ok((n.clone(), rig.grab(n, None)?, t))
            })
            .collect::<Result<Vec<_>, CameraError>>()?
    };
    grabs
        .into_iter()
        .map(|(n, g, t)| {
            let f = g
                .wait(t)
                .and_then(|(_, raw)| raw.frame())
                .map_err(|e| CmdError::new("failed", format!("kamera „{n}”: {e}")))?;
            Ok((n, f))
        })
        .collect()
}

/// Kamera wskazana albo jedyna, razem z jej ustawieniami.
fn pick(s: &Session, name: Option<&str>) -> Result<Camera, CmdError> {
    Ok(lock(&s.cameras).choose(name, s.device.as_deref())?.clone())
}

fn one(s: &Session, name: Option<&str>) -> Result<(Camera, Frame), CmdError> {
    let c = pick(s, name)?;
    let f = frames(s, std::slice::from_ref(&c.name))?.remove(0).1;
    Ok((c, f))
}

/// Kamery nakładki: wskazane albo wszystkie wyrównane kamery bieżącego urządzenia.
fn overlay_names(s: &RigHandle, device: Option<&str>, names: Option<&[String]>) -> Vec<String> {
    match names {
        Some(n) => n.to_vec(),
        None => lock(s)
            .of_device(device)
            .into_iter()
            .filter(|c| c.in_overlay && c.alignment.is_some())
            .map(|c| c.name.clone())
            .collect(),
    }
}

/// Skąd wziąć obraz stołu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TableSource {
    /// Nowe zdjęcie.
    #[default]
    Camera,
    /// Obraz stołu, który już jest pod projektem.
    Overlay,
}

/// Pozycja głowicy, jeśli któraś z kamer jeździ razem z nią.
fn head_for(s: &Session, names: &[String]) -> Result<Option<[f64; 2]>, CmdError> {
    let on_head = {
        let r = lock(&s.cameras);
        names.iter().any(|n| r.camera(n).is_ok_and(|c| c.on_head))
    };
    on_head
        .then(|| crate::machine::head_position(s))
        .transpose()
}

/// Kamery wyrównane do stołu: wskazana albo wszystkie z nakładki.
fn aligned(s: &Session, name: Option<&str>) -> Result<Vec<String>, CmdError> {
    let one = name.map(|n| vec![n.to_string()]);
    let names = overlay_names(&s.cameras, s.device.as_deref(), one.as_deref());
    ready(s, &names)?;
    Ok(names)
}

/// Brak wyrównania wychodzi na jaw przed czekaniem na obraz.
fn ready(s: &Session, names: &[String]) -> Result<(), CmdError> {
    if names.is_empty() {
        return Err(CmdError::new(
            "invalid_state",
            "żadna kamera nie jest wyrównana do stołu — zrób to w oknie Kamera",
        ));
    }
    let r = lock(&s.cameras);
    for n in names {
        if r.camera(n)?.alignment.is_none() {
            return Err(CmdError::new(
                "invalid_state",
                format!("kamera „{n}” nie jest wyrównana do stołu"),
            ));
        }
    }
    Ok(())
}

/// Obraz stołu w mm: nowe zdjęcie albo obraz spod projektu.
pub(crate) fn table(
    s: &Session,
    name: Option<&str>,
    source: TableSource,
    height: f64,
) -> Result<(std::sync::Arc<Rgba>, Bed), CmdError> {
    if !(0.0..=300.0).contains(&height) {
        return Err(invalid("height: 0–300 mm"));
    }
    if source == TableSource::Overlay {
        let r = lock(&s.cameras);
        return r.overlay().map(|o| (o.image(), o.bed)).ok_or_else(|| {
            CmdError::new(
                "invalid_state",
                "nie ma obrazu stołu — zrób go poleceniem camera.overlay_update albo skanowaniem",
            )
        });
    }
    let names = aligned(s, name)?;
    let head = head_for(s, &names)?;
    let f = frames(s, &names)?;
    let (img, bed) = lock(&s.cameras).table(&f, table_box(&s.doc), height, head)?;
    Ok((std::sync::Arc::new(img), bed))
}

/// Obraz pustego stołu, jeśli zrobiono go dla tego samego obszaru.
pub(crate) fn empty_bed(s: &Session) -> Option<std::sync::Arc<Rgba>> {
    let area = table_box(&s.doc);
    let r = lock(&s.cameras);
    r.empty
        .as_ref()
        .filter(|e| e.0 == area)
        .map(|e| e.1.clone())
}

pub(crate) fn remember_empty(s: &Session, img: Option<std::sync::Arc<Rgba>>) {
    let area = table_box(&s.doc);
    lock(&s.cameras).empty = img.map(|i| (area, i));
}

/// Otwarcie kamer, których użyje polecenie `id`, przed zajęciem rdzenia: pierwsza klatka może
/// potrwać kilka sekund i nie może w tym czasie wstrzymywać innych poleceń. `None` = nic do
/// zrobienia. Błąd kamery zgłosi samo polecenie.
pub fn prepare(
    rig: &RigHandle,
    device: Option<&str>,
    id: &str,
    params: &Value,
) -> Option<Box<dyn FnOnce() + Send>> {
    let names = match id {
        "camera.overlay_update" => {
            let n: Option<Vec<String>> = params
                .get("cameras")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            overlay_names(rig, device, n.as_deref())
        }
        "pnc.detect" | "stock.detect" | "stock.follow" | "stock.empty" => {
            let set = |k: &str, v: Value| params.get(k) == Some(&v);
            if set("source", "overlay".into()) || set("clear", true.into()) {
                return None;
            }
            let n = params
                .get("camera")
                .and_then(Value::as_str)
                .map(|n| vec![n.to_string()]);
            overlay_names(rig, device, n.as_deref())
        }
        "camera.scan_shot" => vec![lock(rig).scan.as_ref()?.camera.clone()],
        "camera.capture"
        | "camera.capture_save"
        | "camera.controls"
        | "camera.control_set"
        | "camera.calibrate_add"
        | "camera.align_auto"
        | "camera.preset_apply" => {
            let n = params.get("camera").and_then(Value::as_str);
            let r = lock(rig);
            let c = r.choose(n, device).ok()?;
            vec![c.name.clone()]
        }
        _ => return None,
    };
    // zdjęcie robi się zawsze tutaj; regulacjom wystarcza otwarta kamera
    let frame = !matches!(
        id,
        "camera.controls" | "camera.control_set" | "camera.preset_apply"
    );
    let grabs: Vec<_> = {
        let mut r = lock(rig);
        names
            .iter()
            .filter(|n| frame || !r.is_open(n))
            .cloned()
            .collect::<Vec<_>>()
            .iter()
            .filter_map(|n| r.grab(n, None).ok())
            .collect()
    };
    if grabs.is_empty() {
        return None;
    }
    Some(Box::new(move || {
        bc_camera::stream::prepare(&grabs, FIRST_FRAME)
    }))
}

/// Klatka podglądu na żywo dla okna: JPEG, rozmiar oryginału i numer klatki.
pub struct LiveFrame {
    pub jpeg: Vec<u8>,
    pub size: [u32; 2],
    pub seq: u64,
}

/// Czeka na klatkę nowszą niż `after`; wołane przez host poza blokadą rdzenia.
pub fn live(
    rig: &RigHandle,
    name: &str,
    after: Option<u64>,
    side: u32,
    rectified: bool,
) -> Result<LiveFrame, String> {
    let (grab, lens) = {
        let mut r = lock(rig);
        let lens = r.camera(name).map_err(|e| e.to_string())?.lens.clone();
        (r.grab(name, after).map_err(|e| e.to_string())?, lens)
    };
    let (seq, raw) = grab.wait(FIRST_FRAME).map_err(|e| e.to_string())?;
    let e = |e: CameraError| e.to_string();
    let mut f = raw.frame().map_err(e)?;
    let size = [f.w, f.h];
    if let (true, Some(l)) = (rectified, &lens) {
        f = flat(undistort(&f, l).map_err(e)?);
    }
    let jpeg = f.shrink(side.clamp(64, 4096)).jpeg(82).map_err(e)?;
    Ok(LiveFrame { jpeg, size, seq })
}

/// Stan nakładki dla okna.
pub struct OverlayState {
    pub version: u64,
    /// Obszar [x0, y0, x1, y1], mm.
    pub bbox: [f64; 4],
    pub visible: bool,
    pub opacity: f64,
}

pub fn overlay_state(rig: &RigHandle) -> Option<OverlayState> {
    let r = lock(rig);
    let look = r.config().overlay;
    r.overlay().map(|o| OverlayState {
        version: o.version,
        bbox: o.bed.bbox,
        visible: look.visible,
        opacity: look.opacity,
    })
}

/// Numer wersji i PNG nakładki.
pub fn overlay_png(rig: &RigHandle) -> Option<(u64, std::sync::Arc<Vec<u8>>)> {
    lock(rig).overlay().map(|o| (o.version, o.png.clone()))
}

/// RGB z obrazu RGBA; miejsca bez obrazu są czarne.
fn flat(i: bc_camera::align::Rgba) -> Frame {
    Frame {
        w: i.w,
        h: i.h,
        rgb: i
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|c| {
                if c[3] == 0 {
                    [0; 3]
                } else {
                    [c[0], c[1], c[2]]
                }
            })
            .collect(),
    }
}

// ---------- lista i zapis ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Serialize, JsonSchema)]
struct CameraInfo {
    #[serde(flatten)]
    camera: Camera,
    /// Czy kamera należy do bieżącego urządzenia.
    active: bool,
    /// Czy kamera jest teraz otwarta.
    open: bool,
    /// Zdjęcia wzorca zebrane do kalibracji.
    views: usize,
}

#[derive(Serialize, JsonSchema)]
struct OverlayInfo {
    /// Czy obraz stołu istnieje.
    present: bool,
    visible: bool,
    opacity: f64,
    /// Rozmycie, mm.
    blur: f64,
    /// Kamery, z których powstał obraz.
    cameras: Vec<String>,
    /// Obszar obrazu [x0, y0, x1, y1], mm.
    bbox: Option<[f64; 4]>,
}

#[derive(Serialize, JsonSchema)]
struct ListResult {
    cameras: Vec<CameraInfo>,
    overlay: OverlayInfo,
    /// Ostatni arkusz wyrównania (camera.pattern_bed).
    targets: Option<Targets>,
}

fn overlay_info(s: &Session) -> OverlayInfo {
    let r = lock(&s.cameras);
    let (l, o) = (r.config().overlay, r.overlay());
    OverlayInfo {
        present: o.is_some(),
        visible: l.visible,
        opacity: l.opacity,
        blur: l.blur,
        cameras: o.map(|o| o.cameras.clone()).unwrap_or_default(),
        bbox: o.map(|o| o.bed.bbox),
    }
}

fn camera_list(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    let overlay = overlay_info(s);
    let r = lock(&s.cameras);
    ok(ListResult {
        cameras: r
            .config()
            .cameras
            .iter()
            .map(|c| CameraInfo {
                active: c.device.is_none() || c.device == s.device,
                open: r.is_open(&c.name),
                views: r.views(&c.name).map_or(0, |v| v.views.len()),
                camera: c.clone(),
            })
            .collect(),
        overlay,
        targets: r.config().targets.clone(),
    })
}

#[derive(Serialize, JsonSchema)]
struct DevicesResult {
    devices: Vec<UsbCamera>,
}

fn camera_devices(_: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    ok(DevicesResult {
        devices: bc_camera::usb::devices().map_err(|e| CmdError::new("failed", e))?,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveParams {
    /// Nazwa kamery.
    name: String,
    /// Zmieniana kamera (dotychczasowa nazwa); brak = nowa kamera.
    #[serde(default)]
    old: Option<String>,
    /// Źródło obrazu; wymagane dla nowej kamery.
    #[serde(default)]
    source: Option<Source>,
    /// Profil urządzenia, przy którym stoi kamera; null = każdy.
    #[serde(default, deserialize_with = "some")]
    device: Option<Option<String>>,
    /// Czy kamera wchodzi do nakładki.
    #[serde(default)]
    in_overlay: Option<bool>,
    /// Kamera przymocowana do głowicy (zmiana usuwa wyrównanie).
    #[serde(default)]
    on_head: Option<bool>,
}

#[derive(Serialize, JsonSchema)]
struct NameResult {
    name: String,
}

fn camera_save(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SaveParams = parse(p)?;
    if let Some(Some(d)) = &p.device {
        let m = s
            .machines
            .lock()
            .map_err(|_| CmdError::new("failed", "urządzenia niedostępne"))?;
        if m.profile(d).is_none() {
            return Err(CmdError::new(
                "not_found",
                format!("nie ma profilu urządzenia „{d}”"),
            ));
        }
    }
    let mut r = lock(&s.cameras);
    let mut c = match (&p.old, p.source) {
        (Some(o), source) => {
            let mut c = r.camera(o)?.clone();
            if let Some(n) = source.filter(|n| *n != c.source) {
                // inna kamera: kalibracja i ustawienia poprzedniej nie mają sensu
                c = blank(&c.name, n, &c);
            }
            c
        }
        (None, Some(source)) => Camera {
            name: String::new(),
            source,
            device: None,
            in_overlay: true,
            settings: Settings::new(),
            presets: BTreeMap::new(),
            lens: None,
            alignment: None,
            on_head: false,
            aligned_at: None,
        },
        (None, None) => return Err(invalid("source: podaj źródło obrazu nowej kamery")),
    };
    c.name = p.name.trim().to_string();
    c.device = p.device.unwrap_or(c.device);
    c.in_overlay = p.in_overlay.unwrap_or(c.in_overlay);
    if let Some(h) = p.on_head.filter(|h| *h != c.on_head) {
        c.on_head = h;
        (c.alignment, c.aligned_at) = (None, None);
    }
    r.put(p.old.as_deref(), c.clone())?;
    ok(NameResult { name: c.name })
}

fn blank(name: &str, source: Source, old: &Camera) -> Camera {
    // zmiana samej rozdzielczości tej samej kamery zostawia ustawienia i presety
    let same = matches!((&source, &old.source),
        (Source::Usb { device: a, .. }, Source::Usb { device: b, .. }) if a == b);
    Camera {
        name: name.into(),
        source,
        device: old.device.clone(),
        in_overlay: old.in_overlay,
        settings: if same {
            old.settings.clone()
        } else {
            Settings::new()
        },
        presets: if same {
            old.presets.clone()
        } else {
            BTreeMap::new()
        },
        lens: old.lens.clone().filter(|_| same),
        alignment: old.alignment.clone().filter(|_| same),
        on_head: old.on_head,
        aligned_at: old.aligned_at.filter(|_| same),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NameParams {
    name: String,
}

fn camera_remove(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: NameParams = parse(p)?;
    lock(&s.cameras).remove(&p.name)?;
    ok(NameResult { name: p.name })
}

// ---------- przechwycenie ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CaptureParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// true = obraz stołu w mm (kamera wyrównana) albo bez zniekształceń obiektywu (tylko skalibrowana); false = surowy.
    #[serde(default)]
    rectified: bool,
    /// Dłuższy bok obrazu, 64–4096 px (domyślnie 1600).
    #[serde(default)]
    max_size: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
struct CaptureResult {
    camera: String,
    /// raw | undistorted | bed
    kind: &'static str,
    width: u32,
    height: u32,
    /// Obszar stołu na obrazie [x0, y0, x1, y1], mm (tylko kind = bed).
    bbox: Option<[f64; 4]>,
    px_per_mm: Option<f64>,
    /// Obraz PNG w Base64.
    png: String,
}

struct Shot {
    camera: String,
    kind: &'static str,
    size: [u32; 2],
    bed: Option<Bed>,
    png: Vec<u8>,
}

fn table_box(doc: &Document) -> [f64; 4] {
    [0.0, 0.0, doc.workspace.width, doc.workspace.height]
}

fn shoot(
    s: &Session,
    name: Option<&str>,
    rectified: bool,
    side: Option<u32>,
) -> Result<Shot, CmdError> {
    let (c, f) = one(s, name)?;
    let (kind, bed, png, size) = if !rectified {
        let f = f.shrink(side.unwrap_or(u32::MAX));
        ("raw", None, f.png()?, [f.w, f.h])
    } else if c.alignment.is_some() {
        let bed = Bed::fit(table_box(&s.doc), side.unwrap_or(bc_camera::rig::BED_SIDE))?;
        let head = head_for(s, std::slice::from_ref(&c.name))?;
        let r = lock(&s.cameras);
        let i = bc_camera::align::bed_image(&[r.look(&c.name, &f, head)?], bed, 0.0)?;
        ("bed", Some(bed), i.png()?, [i.w, i.h])
    } else if let Some(l) = &c.lens {
        let i = flat(undistort(&f, l)?).shrink(side.unwrap_or(u32::MAX));
        ("undistorted", None, i.png()?, [i.w, i.h])
    } else {
        return Err(CmdError::new(
            "invalid_state",
            format!(
                "kamera „{}” nie ma kalibracji obiektywu ani wyrównania — zrób je w oknie Kamera albo weź obraz surowy (rectified: false)",
                c.name
            ),
        ));
    };
    Ok(Shot {
        camera: c.name,
        kind,
        size,
        bed,
        png,
    })
}

fn camera_capture(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: CaptureParams = parse(p)?;
    let side = p.max_size.unwrap_or(DEFAULT_SIDE);
    if !(64..=4096).contains(&side) {
        return Err(invalid("max_size: 64–4096"));
    }
    let r = shoot(s, p.camera.as_deref(), p.rectified, Some(side))?;
    ok(CaptureResult {
        camera: r.camera,
        kind: r.kind,
        width: r.size[0],
        height: r.size[1],
        bbox: r.bed.map(|b| b.bbox),
        px_per_mm: r.bed.map(|b| b.px_per_mm),
        png: base64::engine::general_purpose::STANDARD.encode(&r.png),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CaptureSaveParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// Jak w camera.capture.
    #[serde(default)]
    rectified: bool,
    /// Plik docelowy .png.
    path: String,
}

#[derive(Serialize, JsonSchema)]
struct FileResult {
    path: String,
    width: u32,
    height: u32,
}

fn png_path(path: &str) -> Result<&std::path::Path, CmdError> {
    let p = std::path::Path::new(path);
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(invalid("path: plik z rozszerzeniem .png"));
    }
    Ok(p)
}

fn write(path: &str, png: &[u8], size: [u32; 2]) -> Result<Value, CmdError> {
    std::fs::write(png_path(path)?, png)
        .map_err(|e| CmdError::new("failed", format!("{path}: {e}")))?;
    ok(FileResult {
        path: path.into(),
        width: size[0],
        height: size[1],
    })
}

fn camera_capture_save(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: CaptureSaveParams = parse(p)?;
    png_path(&p.path)?;
    let r = shoot(s, p.camera.as_deref(), p.rectified, None)?;
    write(&p.path, &r.png, r.size)
}

// ---------- nakładka ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateParams {
    /// Kamery do złożenia; brak = wszystkie wyrównane kamery bieżącego urządzenia.
    #[serde(default)]
    cameras: Option<Vec<String>>,
    /// Grubość materiału na stole, mm (0–300): poprawia położenie obrazu; wymaga kalibracji obiektywu.
    #[serde(default)]
    height: f64,
}

fn overlay_update(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: UpdateParams = parse(p)?;
    if !(0.0..=300.0).contains(&p.height) {
        return Err(invalid("height: 0–300 mm"));
    }
    let mut names = overlay_names(&s.cameras, s.device.as_deref(), p.cameras.as_deref());
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    ready(s, &names)?;
    let head = head_for(s, &names)?;
    let f = frames(s, &names)?;
    let bbox = table_box(&s.doc);
    {
        let mut r = lock(&s.cameras);
        let (img, bed) = r.table(&f, bbox, p.height, head)?;
        r.show(img, bed, names)?;
    }
    ok(overlay_info(s))
}

// ---------- skanowanie kamerą na głowicy ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScanParams {
    /// Kamera na głowicy; brak = jedyna taka kamera.
    #[serde(default)]
    camera: Option<String>,
    /// Część wspólna sąsiednich zdjęć (0,1–0,8; domyślnie 0,3).
    #[serde(default)]
    overlap: Option<f64>,
    /// Obszar [x0, y0, x1, y1], mm; brak = cały obszar roboczy.
    #[serde(default)]
    area: Option<[f64; 4]>,
    /// Grubość materiału na stole, mm (0–300); wymaga kalibracji obiektywu.
    #[serde(default)]
    height: f64,
}

#[derive(Serialize, JsonSchema)]
struct ScanPlan {
    camera: String,
    /// Kolejne położenia głowicy [x, y], mm. Po dojechaniu do każdego zrób zdjęcie poleceniem camera.scan_shot.
    positions: Vec<[f64; 2]>,
    /// Pole widzenia jednego zdjęcia [szerokość, wysokość], mm.
    view: [f64; 2],
    /// Czy głowica sięga tak, żeby kamera zobaczyła cały obszar.
    whole: bool,
}

const MAX_SHOTS: usize = 400;

fn scan_start(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ScanParams = parse(p)?;
    let overlap = p.overlap.unwrap_or(0.3);
    if !(0.1..=0.8).contains(&overlap) {
        return Err(invalid("overlap: 0,1–0,8"));
    }
    if !(0.0..=300.0).contains(&p.height) {
        return Err(invalid("height: 0–300 mm"));
    }
    crate::pnc::check_start(s)?;
    let bed = table_box(&s.doc);
    let area = p.area.unwrap_or(bed);
    if !(area[0] < area[2] && area[1] < area[3]) || area.iter().any(|v| !v.is_finite()) {
        return Err(invalid("area: [x0, y0, x1, y1] w mm"));
    }
    let c = match &p.camera {
        Some(n) => pick(s, Some(n))?,
        None => {
            let r = lock(&s.cameras);
            let all: Vec<_> = r
                .of_device(s.device.as_deref())
                .into_iter()
                .filter(|c| c.on_head)
                .cloned()
                .collect();
            match <[Camera; 1]>::try_from(all) {
                Ok([c]) => c,
                Err(v) if v.is_empty() => {
                    return Err(CmdError::new(
                        "invalid_state",
                        "żadna kamera nie jest oznaczona jako kamera na głowicy",
                    ))
                }
                Err(_) => return Err(invalid("camera: wybierz jedną z kamer na głowicy")),
            }
        }
    };
    let (Some(a), Some(at), true) = (&c.alignment, c.aligned_at, c.on_head) else {
        return Err(CmdError::new(
            "invalid_state",
            format!(
                "kamera „{}” musi być oznaczona jako kamera na głowicy i wyrównana do stołu",
                c.name
            ),
        ));
    };
    let [x, y, w, h] = a.view(c.lens.as_ref(), p.height).ok_or_else(|| {
        CmdError::new(
            "failed",
            "nie można wyznaczyć pola widzenia — wyrównaj kamerę ponownie",
        )
    })?;
    // kamera widzi stół obok głowicy
    let off = [x - at[0], y - at[1]];
    let axis = |i: usize, view: f64| -> (Vec<f64>, bool) {
        let (lo, hi) = (area[i] + view / 2.0, area[i + 2] - view / 2.0);
        let centers = if hi <= lo {
            vec![(area[i] + area[i + 2]) / 2.0]
        } else {
            let n = ((hi - lo) / (view * (1.0 - overlap))).ceil().max(1.0);
            (0..=n as usize)
                .map(|k| lo + (hi - lo) * k as f64 / n)
                .collect()
        };
        let mut whole = true;
        let mut out: Vec<f64> = centers
            .into_iter()
            .map(|v| {
                let v = v - off[i];
                let k = v.clamp(0.0, bed[i + 2]);
                whole &= (v - k).abs() < 0.5;
                k
            })
            .collect();
        out.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        (out, whole)
    };
    let ((xs, wx), (ys, wy)) = (axis(0, w), axis(1, h));
    if xs.len() * ys.len() > MAX_SHOTS {
        return Err(invalid(format!(
            "skanowanie wymagałoby {} zdjęć, a może mieć najwyżej {MAX_SHOTS} — zmniejsz obszar albo część wspólną",
            xs.len() * ys.len()
        )));
    }
    let mut positions = Vec::new();
    for (i, y) in ys.iter().enumerate() {
        let row = xs.iter().map(|x| [*x, *y]);
        if i % 2 == 0 {
            positions.extend(row);
        } else {
            positions.extend(row.rev());
        }
    }
    let mosaic = Mosaic::new(Bed::fit(bed, bc_camera::rig::BED_SIDE)?, p.height);
    lock(&s.cameras).scan = Some(Scan {
        camera: c.name.clone(),
        mosaic,
        shots: 0,
    });
    ok(ScanPlan {
        camera: c.name,
        positions,
        view: [w, h],
        whole: wx && wy,
    })
}

#[derive(Serialize, JsonSchema)]
struct ScanShot {
    /// Pozycja głowicy przy zdjęciu, mm.
    head: [f64; 2],
    /// Liczba zdjęć w tym skanowaniu.
    shots: usize,
}

fn no_scan() -> CmdError {
    CmdError::new(
        "invalid_state",
        "skanowanie nie jest rozpoczęte (camera.scan_start)",
    )
}

fn scan_shot(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    let name = {
        let r = lock(&s.cameras);
        r.scan.as_ref().ok_or_else(no_scan)?.camera.clone()
    };
    let head = crate::machine::head_position(s)?;
    let f = frames(s, std::slice::from_ref(&name))?.remove(0).1;
    let mut r = lock(&s.cameras);
    let mut scan = r.scan.take().ok_or_else(no_scan)?;
    let done = match r.look(&name, &f, Some(head)) {
        Ok(k) => scan.mosaic.add(&k),
        Err(e) => Err(e),
    };
    scan.shots += usize::from(done.is_ok());
    let shots = scan.shots;
    r.scan = Some(scan);
    done?;
    ok(ScanShot { head, shots })
}

fn scan_finish(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    {
        let mut r = lock(&s.cameras);
        let k = r.scan.take().ok_or_else(no_scan)?;
        if k.shots == 0 {
            return Err(CmdError::new(
                "invalid_state",
                "nie zrobiono żadnego zdjęcia",
            ));
        }
        r.show(k.mosaic.image(), k.mosaic.bed, vec![k.camera])?;
    }
    ok(overlay_info(s))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LookParams {
    #[serde(default)]
    visible: Option<bool>,
    /// Krycie 0–1.
    #[serde(default)]
    opacity: Option<f64>,
    /// Rozmycie tła, mm (0–50): przy grawerowaniu na zdjęciu pomaga odróżnić projekt od tła.
    #[serde(default)]
    blur: Option<f64>,
}

fn overlay_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: LookParams = parse(p)?;
    {
        let mut r = lock(&s.cameras);
        let l = r.config().overlay;
        r.set_look(OverlayLook {
            visible: p.visible.unwrap_or(l.visible),
            opacity: p.opacity.unwrap_or(l.opacity),
            blur: p.blur.unwrap_or(l.blur),
        })?;
    }
    ok(overlay_info(s))
}

fn overlay_clear(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    lock(&s.cameras).clear_overlay();
    ok(overlay_info(s))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PathParams {
    /// Plik docelowy .png.
    path: String,
}

fn overlay_save(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PathParams = parse(p)?;
    let (png, size) = {
        let r = lock(&s.cameras);
        let o = r.overlay().ok_or_else(|| {
            CmdError::new(
                "invalid_state",
                "nie ma obrazu stołu — zrób go poleceniem camera.overlay_update",
            )
        })?;
        (o.png.clone(), o.bed.size())
    };
    write(&p.path, &png, size)
}

// ---------- regulacje i presety ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OneParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct ControlsResult {
    camera: String,
    controls: Vec<Control>,
    /// Rozdzielczości, które podaje kamera.
    sizes: Vec<[u32; 2]>,
}

fn controls_of(s: &Session, name: &str) -> Result<Value, CmdError> {
    let g = lock(&s.cameras).grab(name, None)?;
    let (controls, sizes) = g.controls(FIRST_FRAME)?;
    ok(ControlsResult {
        camera: name.into(),
        controls,
        sizes,
    })
}

fn camera_controls(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: OneParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    controls_of(s, &c.name)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ControlParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// Regulacja z camera.controls: exposure, white_balance, focus…
    name: String,
    #[serde(default)]
    value: Option<i64>,
    /// true = kamera dobiera wartość sama.
    #[serde(default)]
    auto: bool,
}

/// Ustawia regulacje w otwartej kamerze i dopiero po sukcesie zapamiętuje.
fn apply(s: &Session, name: &str, set: &Settings) -> Result<(), CmdError> {
    let g = lock(&s.cameras).grab(name, None)?;
    g.controls(FIRST_FRAME)?;
    for (n, v) in set {
        g.set(n, *v, NEXT_FRAME)?;
        lock(&s.cameras)
            .camera_mut(name)?
            .settings
            .insert(n.clone(), *v);
    }
    Ok(())
}

fn control_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ControlParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    let value = match p.value {
        Some(v) => v,
        None if p.auto => 0,
        None => return Err(invalid("value: podaj wartość albo auto: true")),
    };
    let set = Settings::from([(
        p.name,
        Setting {
            value,
            auto: p.auto,
        },
    )]);
    apply(s, &c.name, &set)?;
    controls_of(s, &c.name)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PresetParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// Nazwa presetu.
    preset: String,
}

#[derive(Serialize, JsonSchema)]
struct PresetsResult {
    camera: String,
    presets: Vec<String>,
}

fn presets(s: &Session, name: &str) -> Result<Value, CmdError> {
    ok(PresetsResult {
        camera: name.into(),
        presets: lock(&s.cameras)
            .camera(name)?
            .presets
            .keys()
            .cloned()
            .collect(),
    })
}

fn preset_save(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PresetParams = parse(p)?;
    let n = p.preset.trim().to_string();
    if n.is_empty() || n.chars().count() > 60 {
        return Err(invalid("preset: 1–60 znaków"));
    }
    let c = pick(s, p.camera.as_deref())?;
    // stan kamery, a nie tylko to, co zmienił użytkownik
    let g = lock(&s.cameras).grab(&c.name, None)?;
    let (controls, _) = g.controls(FIRST_FRAME)?;
    if controls.is_empty() {
        return Err(CmdError::new(
            "invalid_state",
            format!("kamera „{}” nie ma regulacji dostępnych z programu", c.name),
        ));
    }
    let set: Settings = controls
        .into_iter()
        .map(|c| {
            let v = Setting {
                value: c.value,
                auto: c.auto == Some(true),
            };
            (c.name, v)
        })
        .collect();
    lock(&s.cameras).camera_mut(&c.name)?.presets.insert(n, set);
    presets(s, &c.name)
}

fn preset_of(c: &Camera, name: &str) -> Result<Settings, CmdError> {
    c.presets.get(name).cloned().ok_or_else(|| {
        CmdError::new(
            "not_found",
            format!("kamera „{}” nie ma presetu „{name}”", c.name),
        )
    })
}

fn preset_apply(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PresetParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    apply(s, &c.name, &preset_of(&c, &p.preset)?)?;
    controls_of(s, &c.name)
}

fn preset_remove(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PresetParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    preset_of(&c, &p.preset)?;
    lock(&s.cameras)
        .camera_mut(&c.name)?
        .presets
        .remove(&p.preset);
    presets(s, &c.name)
}

// ---------- wzorce w projekcie ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PatternParams {
    /// chessboard | dots | apriltag
    kind: PatternKind,
    /// Szachownica: pola w poziomie; kropki i znaczniki: ich liczba (domyślnie 10 × 7, znaczniki 6 × 4).
    #[serde(default)]
    cols: Option<u32>,
    #[serde(default)]
    rows: Option<u32>,
    /// Odstęp sąsiednich pól, kropek albo znaczników, mm (domyślnie 20, znaczniki 30).
    #[serde(default)]
    step: Option<f64>,
    /// Lewy dolny róg wzorca, mm.
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}

/// Wzorzec z wartościami domyślnymi.
fn full(
    kind: PatternKind,
    cols: Option<u32>,
    rows: Option<u32>,
    step: Option<f64>,
) -> Result<Pattern, CmdError> {
    let (c, r, s) = match kind {
        PatternKind::Apriltag => (6, 4, 30.0),
        _ => (10, 7, 20.0),
    };
    let p = Pattern {
        kind,
        cols: cols.unwrap_or(c),
        rows: rows.unwrap_or(r),
        step: step.unwrap_or(s),
    };
    p.validate()?;
    Ok(p)
}

#[derive(Serialize, JsonSchema)]
struct PatternResult {
    ids: Vec<ObjectId>,
    /// Szerokość i wysokość wzorca, mm.
    size: [f64; 2],
}

fn camera_pattern(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PatternParams = parse(p)?;
    let (x, y) = (finite("x", p.x)?, finite("y", p.y)?);
    let k = full(p.kind, p.cols, p.rows, p.step)?;
    let (cols, rows) = (f64::from(k.cols), f64::from(k.rows));
    let layer = fill_layer(&mut s.doc);
    let mut ids = Vec::new();
    match k.kind {
        PatternKind::Apriltag => {
            for i in 0..k.cols * k.rows {
                let (c, r) = (f64::from(i % k.cols), f64::from(i / k.cols));
                // numery wierszami od góry; znacznik z cichą strefą ma dokładnie `step` mm
                let at = (x + c * k.step, y + (rows - 1.0 - r) * k.step);
                ids.push(add_marker(s, layer, i as usize, k.step / 10.0, at)?);
            }
        }
        kind => {
            let mut path = BezPath::new();
            for r in 0..k.rows {
                for c in 0..k.cols {
                    let (px, py) = (x + f64::from(c) * k.step, y + f64::from(r) * k.step);
                    if kind == PatternKind::Dots {
                        let (q, h) = (k.step / 4.0, k.step / 2.0);
                        path.extend(bc_geom::ellipse_path(px + h, py + h, q, q));
                    } else if (c + k.rows - 1 - r) % 2 == 0 {
                        path.extend(bc_geom::rect_path(px, py, k.step, k.step, 0.0));
                    }
                }
            }
            created(s, layer, Kind::Path { d: path.to_svg() })?;
            ids.extend(s.selection.first());
        }
    }
    ensure_in_range(&s.doc, &ids)?;
    s.selection = ids.clone();
    ok(PatternResult {
        ids,
        size: [cols * k.step, rows * k.step],
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BedParams {
    /// Odległość skrajnych krzyżyków od brzegu obszaru roboczego, mm (domyślnie 15).
    #[serde(default)]
    margin: Option<f64>,
    /// Bok znacznika AprilTag, mm (domyślnie 24).
    #[serde(default)]
    marker: Option<f64>,
    /// Warstwa krzyżyków (domyślnie pierwsza); znaczniki trafiają na warstwę z wypełnieniem.
    #[serde(default)]
    layer: Option<u8>,
}

#[derive(Serialize, JsonSchema)]
struct BedResult {
    ids: Vec<ObjectId>,
    /// Krzyżyki i znaczniki zapamiętane do wyrównania.
    targets: Targets,
}

/// Arkusz wyrównania: 9 krzyżyków i 5 znaczników na całym obszarze roboczym.
fn pattern_bed(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: BedParams = parse(p)?;
    let (margin, marker) = (p.margin.unwrap_or(15.0), p.marker.unwrap_or(24.0));
    if !(5.0..=500.0).contains(&margin) || !(8.0..=200.0).contains(&marker) {
        return Err(invalid("margin: 5–500 mm, marker: 8–200 mm"));
    }
    let [_, _, w, h] = table_box(&s.doc);
    let (cross, gap) = (5.0, 4.0);
    // między krzyżykami musi się zmieścić znacznik z cichą strefą
    let module = marker / 8.0;
    let need = 2.0 * margin + 3.0 * (marker + 2.0 * module) + 4.0 * (cross + gap);
    if w < need || h < need {
        return Err(invalid(format!(
            "arkusz potrzebuje obszaru co najmniej {need:.0} × {need:.0} mm — zmniejsz margin albo marker"
        )));
    }
    let xs = [margin, w / 2.0, w - margin];
    let ys = [h - margin, h / 2.0, margin];
    let mut t = Targets::default();
    let mut ids = Vec::new();
    let line = p.layer.unwrap_or_else(default_layer);
    for y in ys {
        for x in xs {
            t.marks.push([x, y]);
            let mut c = BezPath::new();
            for (a, b) in [
                ((x - cross, y), (x + cross, y)),
                ((x, y - cross), (x, y + cross)),
            ] {
                c.move_to(a);
                c.line_to(b);
            }
            created(s, line, Kind::Path { d: c.to_svg() })?;
            ids.extend(s.selection.first());
        }
    }
    let fill = fill_layer(&mut s.doc);
    // znaczniki po wewnętrznej stronie narożnych krzyżyków i jeden obok środkowego
    let full = marker + 2.0 * module;
    let near = cross + gap;
    let spots = [
        (xs[0] + near, ys[0] - near - full),
        (xs[2] - near - full, ys[0] - near - full),
        (xs[1] + near, ys[1] - near - full),
        (xs[0] + near, ys[2] + near),
        (xs[2] - near - full, ys[2] + near),
    ];
    for (id, at) in spots.into_iter().enumerate() {
        ids.push(add_marker(s, fill, id, module, at)?);
        let (x, y) = (at.0 + module, at.1 + module);
        t.markers.push(Marker {
            family: FAMILY.into(),
            id,
            corners: [
                [x, y + marker],
                [x + marker, y + marker],
                [x + marker, y],
                [x, y],
            ],
        });
    }
    s.selection = ids.clone();
    lock(&s.cameras).edit().targets = Some(t.clone());
    ok(BedResult { ids, targets: t })
}

// ---------- kalibracja ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ViewParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// chessboard | dots | apriltag
    kind: PatternKind,
    /// Szachownica: pola w poziomie; kropki i znaczniki: ich liczba (domyślnie 10 × 7, znaczniki 6 × 4).
    #[serde(default)]
    cols: Option<u32>,
    #[serde(default)]
    rows: Option<u32>,
    /// Odstęp sąsiednich pól, kropek albo znaczników, mm (domyślnie 20, znaczniki 30).
    #[serde(default)]
    step: Option<f64>,
}

#[derive(Serialize, JsonSchema)]
struct ViewResult {
    camera: String,
    /// Liczba zebranych zdjęć wzorca.
    views: usize,
    /// Położenie rozpoznanych punktów na ostatnim zdjęciu, piksele.
    points: Vec<[f64; 2]>,
    /// Rozmiar zdjęcia, piksele.
    size: [u32; 2],
}

fn calibrate_add(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ViewParams = parse(p)?;
    let k = full(p.kind, p.cols, p.rows, p.step)?;
    let (c, f) = one(s, p.camera.as_deref())?;
    let v = find_pattern(&f.gray(), &k)?;
    let points = v.iter().map(|p| p.1).collect();
    let size = [f.w, f.h];
    let mut r = lock(&s.cameras);
    let views = r.add_view(&c.name, k, size, v)?.views.len();
    ok(ViewResult {
        camera: c.name,
        views,
        points,
        size,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SolveParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// Model obiektywu; brak = dobrany do zdjęć.
    #[serde(default)]
    model: Option<LensModel>,
}

#[derive(Serialize, JsonSchema)]
struct SolveResult {
    camera: String,
    model: LensModel,
    quality: Option<Quality>,
    /// Czy kalibracja unieważniła wcześniejsze wyrównanie do stołu.
    alignment_removed: bool,
}

fn calibrate_solve(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SolveParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    let v = lock(&s.cameras).views(&c.name).cloned().ok_or_else(|| {
        CmdError::new(
            "invalid_state",
            "najpierw zrób zdjęcia wzorca (camera.calibrate_add)",
        )
    })?;
    let lens: Lens = calibrate(&v.views, v.size, p.model)?;
    let mut r = lock(&s.cameras);
    let k = r.camera_mut(&c.name)?;
    // wyrównanie jest zapisane w układzie poprzedniego obiektywu
    let alignment_removed = k.alignment.take().is_some();
    k.lens = Some(lens.clone());
    r.clear_views(&c.name);
    ok(SolveResult {
        camera: c.name,
        model: lens.model,
        quality: lens.quality,
        alignment_removed,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ClearParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// Usuń też policzoną kalibrację obiektywu i wyrównanie.
    #[serde(default)]
    lens: bool,
}

fn calibrate_clear(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ClearParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    let mut r = lock(&s.cameras);
    r.clear_views(&c.name);
    if p.lens {
        let k = r.camera_mut(&c.name)?;
        (k.lens, k.alignment) = (None, None);
    }
    ok(NameResult { name: c.name })
}

// ---------- wyrównanie ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Click {
    /// Punkt na surowym obrazie kamery [x, y], piksele.
    px: [f64; 2],
    /// Ten sam punkt na stole [x, y], mm.
    mm: [f64; 2],
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AlignParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// Rozmiar obrazu, na którym wskazano punkty [szerokość, wysokość], piksele.
    size: [u32; 2],
    /// Co najmniej 4 punkty; przy 5 i więcej program podaje błąd wyrównania.
    points: Vec<Click>,
}

#[derive(Serialize, JsonSchema)]
struct AlignResult {
    camera: String,
    alignment: Alignment,
    /// Numery rozpoznanych znaczników.
    markers: Vec<usize>,
    /// no_lens: bez kalibracji obiektywu obraz może być krzywy; few_points: błędu nie da się zmierzyć; large_error: błąd ponad 2 mm.
    warnings: Vec<&'static str>,
}

fn store(s: &Session, c: &Camera, a: Alignment, markers: Vec<usize>) -> Result<Value, CmdError> {
    let mut warnings = Vec::new();
    if c.lens.is_none() {
        warnings.push("no_lens");
    }
    match a.max {
        None => warnings.push("few_points"),
        Some(m) if m > 2.0 => warnings.push("large_error"),
        Some(_) => {}
    }
    let head = head_for(s, std::slice::from_ref(&c.name))?;
    {
        let mut r = lock(&s.cameras);
        let k = r.camera_mut(&c.name)?;
        (k.alignment, k.aligned_at) = (Some(a.clone()), head);
    }
    ok(AlignResult {
        camera: c.name.clone(),
        alignment: a,
        markers,
        warnings,
    })
}

fn camera_align(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: AlignParams = parse(p)?;
    if p.size.iter().any(|v| !(16..=20_000).contains(v)) {
        return Err(invalid("size: rozmiar obrazu w pikselach"));
    }
    if p.points.len() > 200 {
        return Err(invalid("points: najwyżej 200"));
    }
    let c = pick(s, p.camera.as_deref())?;
    let pairs: Vec<_> = p.points.iter().map(|k| (k.px, k.mm)).collect();
    let a = Alignment::fit(c.lens.as_ref(), p.size, &pairs, AlignMethod::Points)?;
    store(s, &c, a, Vec::new())
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum MarkerSource {
    /// Arkusz z camera.pattern_bed.
    Sheet,
    /// Znaczniki narysowane w bieżącym projekcie.
    Document,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AutoParams {
    /// Nazwa kamery; brak = jedyna kamera urządzenia.
    #[serde(default)]
    camera: Option<String>,
    /// sheet = arkusz z camera.pattern_bed, document = znaczniki z projektu; brak = arkusz, a gdy go nie ma, projekt.
    #[serde(default)]
    from: Option<MarkerSource>,
}

/// Znaczniki z projektu z rogami w mm.
pub(crate) fn document_markers(doc: &Document) -> Vec<(ObjectId, Marker)> {
    let mut out = Vec::new();
    for o in doc.all_objects() {
        let Kind::Code { spec, .. } = &o.kind else {
            continue;
        };
        if !matches!(spec.symbology, Symbology::AprilTag | Symbology::Aruco) || o.data.is_some() {
            continue;
        }
        let family = spec
            .family
            .clone()
            .unwrap_or_else(|| spec.symbology.families()[0].to_string());
        let (Some((bits, _)), Ok(id)) = (
            bc_codes::markers::family(&family),
            spec.data.trim().parse::<usize>(),
        ) else {
            continue;
        };
        let q = spec.quiet.unwrap_or(spec.symbology.quiet_zone()[0]);
        let a = f64::from(q) * spec.module;
        let b = a + (bits + 2) as f64 * spec.module;
        let t = doc.parent_affine(o.id).unwrap_or(Affine::IDENTITY) * o.affine();
        // odbicie lustrzane zmienia znacznik w nieczytelny
        if t.determinant() <= 0.0 {
            continue;
        }
        let at = |x: f64, y: f64| {
            let p = t * Point::new(x, y);
            [p.x, p.y]
        };
        let m = Marker {
            family,
            id,
            corners: [at(a, b), at(b, b), at(b, a), at(a, a)],
        };
        out.push((o.id, m));
    }
    out
}

fn align_auto(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: AutoParams = parse(p)?;
    let sheet = lock(&s.cameras).config().targets.clone();
    let markers = match (p.from, sheet) {
        (Some(MarkerSource::Document), _) | (None, None) => {
            document_markers(&s.doc).into_iter().map(|m| m.1).collect()
        }
        (_, Some(t)) => t.markers,
        (Some(MarkerSource::Sheet), None) => Vec::new(),
    };
    if markers.is_empty() {
        return Err(CmdError::new(
            "invalid_state",
            "nie ma znaczników do wyrównania — narysuj arkusz (camera.pattern_bed), wypal go i spróbuj ponownie",
        ));
    }
    let (c, f) = one(s, p.camera.as_deref())?;
    let mut families: Vec<&str> = markers.iter().map(|m| m.family.as_str()).collect();
    families.sort_unstable();
    families.dedup();
    let seen = tags(&f.gray(), &families);
    let mut pairs = Vec::new();
    let mut found = Vec::new();
    for t in &seen {
        let same = |f: &str, id| f == t.family && id == t.id;
        let mut m = markers.iter().filter(|m| same(&m.family, m.id));
        // ten sam numer w dwóch miejscach nie wskazuje jednego położenia
        let (Some(k), None) = (m.next(), m.next()) else {
            continue;
        };
        if seen.iter().filter(|o| same(&o.family, o.id)).count() > 1 {
            continue;
        }
        pairs.extend(t.corners.into_iter().zip(k.corners));
        found.push(t.id);
    }
    if found.len() < 2 {
        return Err(CmdError::new(
            "not_found",
            format!(
                "do wyrównania potrzeba co najmniej 2 znaczników, a rozpoznano {} z {} — popraw światło i ostrość albo wskaż krzyżyki ręcznie",
                found.len(),
                markers.len()
            ),
        ));
    }
    let a = Alignment::fit(c.lens.as_ref(), [f.w, f.h], &pairs, AlignMethod::Markers)?;
    store(s, &c, a, found)
}

fn align_clear(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: OneParams = parse(p)?;
    let c = pick(s, p.camera.as_deref())?;
    lock(&s.cameras).camera_mut(&c.name)?.alignment = None;
    ok(NameResult { name: c.name })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<NoParams, ListResult>(
        r,
        "camera.list",
        "Kamery",
        "Zapisane kamery z kalibracją, wyrównaniem i presetami oraz stan nakładki.",
        Read,
        false,
        &["REQ-03-045", "REQ-12-011"],
        camera_list,
    );
    add::<NoParams, DevicesResult>(
        r,
        "camera.devices",
        "Kamery USB",
        "Kamery USB podłączone do komputera (id i nazwa do camera.save).",
        Read,
        false,
        &["REQ-12-001"],
        camera_devices,
    );
    add::<SaveParams, NameResult>(r, "camera.save", "Zapisz kamerę", "Dodaje kamerę albo zmienia istniejącą (old). Źródło: usb, mjpeg, http (pojedyncze zdjęcie), rtsp (przez program ffmpeg) albo file. Hasła podaje się tylko nazwą zmiennej środowiskowej.", Config, false, &["REQ-12-001", "REQ-12-002", "REQ-12-003", "REQ-12-004", "REQ-12-011"], camera_save);
    add::<NameParams, NameResult>(
        r,
        "camera.remove",
        "Usuń kamerę",
        "Usuwa kamerę razem z jej kalibracją, wyrównaniem i presetami.",
        Config,
        false,
        &["REQ-03-045"],
        camera_remove,
    );
    add::<CaptureParams, CaptureResult>(
        r,
        "camera.capture",
        "Zdjęcie z kamery",
        "Robi zdjęcie i zwraca PNG: surowe albo zrektyfikowane (obraz stołu w mm).",
        Read,
        false,
        &["REQ-12-022", "REQ-15-075"],
        camera_capture,
    );
    add::<CaptureSaveParams, FileResult>(r, "camera.capture_save", "Zapisz zdjęcie z kamery", "Robi zdjęcie, surowe albo zrektyfikowane, i zapisuje je w pełnej rozdzielczości do pliku PNG.", Design, false, &["REQ-12-022"], camera_capture_save);
    add::<UpdateParams, OverlayInfo>(r, "camera.overlay_update", "Aktualizuj nakładkę", "Robi zdjęcia wyrównanymi kamerami i pokazuje obraz stołu pod projektem. Kilka kamer jest zszywanych w jeden obraz.", Design, false, &["REQ-03-005", "REQ-12-011", "REQ-12-023", "REQ-15-076"], overlay_update);
    add::<ScanParams, ScanPlan>(r, "camera.scan_start", "Rozpocznij skanowanie stołu", "Kamera na głowicy: podaje położenia głowicy, z których zdjęcia pokryją cały stół. Głowicę przesuwa device.set_position, a zdjęcia dokłada camera.scan_shot.", Design, false, &["REQ-12-017"], scan_start);
    add::<NoParams, ScanShot>(
        r,
        "camera.scan_shot",
        "Zdjęcie do skanowania",
        "Dokłada do skanowania zdjęcie zrobione w bieżącej pozycji głowicy. Głowica musi stać.",
        Design,
        false,
        &["REQ-12-017"],
        scan_shot,
    );
    add::<NoParams, OverlayInfo>(
        r,
        "camera.scan_finish",
        "Zakończ skanowanie stołu",
        "Składa zdjęcia w jeden obraz stołu i pokazuje go pod projektem.",
        Design,
        false,
        &["REQ-12-017"],
        scan_finish,
    );
    add::<LookParams, OverlayInfo>(
        r,
        "camera.overlay_set",
        "Wygląd nakładki",
        "Widoczność, krycie i rozmycie obrazu stołu.",
        Design,
        false,
        &["REQ-03-005", "REQ-12-021"],
        overlay_set,
    );
    add::<NoParams, OverlayInfo>(
        r,
        "camera.overlay_clear",
        "Usuń nakładkę",
        "Usuwa obraz stołu z obszaru roboczego.",
        Design,
        false,
        &["REQ-03-005"],
        overlay_clear,
    );
    add::<PathParams, FileResult>(
        r,
        "camera.overlay_save",
        "Zapisz tło",
        "Zapisuje bieżący obraz stołu do pliku PNG.",
        Design,
        false,
        &["REQ-12-020"],
        overlay_save,
    );
    add::<OneParams, ControlsResult>(
        r,
        "camera.controls",
        "Regulacje kamery",
        "Ekspozycja, balans bieli, ostrość i inne regulacje kamery USB oraz jej rozdzielczości.",
        Read,
        false,
        &["REQ-12-018"],
        camera_controls,
    );
    add::<ControlParams, ControlsResult>(r, "camera.control_set", "Ustaw regulację kamery", "Zmienia regulację kamery USB: wartość ręczna albo auto. Program pamięta ją i ustawia przy każdym otwarciu kamery.", Design, false, &["REQ-12-018"], control_set);
    add::<PresetParams, PresetsResult>(
        r,
        "camera.preset_save",
        "Zapisz preset kamery",
        "Zapisuje bieżące regulacje kamery pod nazwą.",
        Design,
        false,
        &["REQ-12-019"],
        preset_save,
    );
    add::<PresetParams, ControlsResult>(
        r,
        "camera.preset_apply",
        "Zastosuj preset kamery",
        "Ustawia regulacje zapisane w presecie.",
        Design,
        false,
        &["REQ-12-019"],
        preset_apply,
    );
    add::<PresetParams, PresetsResult>(
        r,
        "camera.preset_remove",
        "Usuń preset kamery",
        "Usuwa preset kamery.",
        Design,
        false,
        &["REQ-12-019"],
        preset_remove,
    );
    add::<PatternParams, PatternResult>(r, "camera.pattern", "Wzorzec kalibracji", "Rysuje wzorzec kalibracji obiektywu: szachownicę, kropki albo siatkę AprilTag. Można go wydrukować na papierze i przykleić do sztywnej płytki.", Design, true, &["REQ-12-012", "REQ-12-013", "REQ-12-014"], camera_pattern);
    add::<BedParams, BedResult>(r, "camera.pattern_bed", "Arkusz wyrównania", "Rysuje arkusz wyrównania na cały obszar roboczy: 9 krzyżyków i 5 znaczników AprilTag. Położenie znaków jest zapamiętane, więc nie przesuwaj ich przed wypaleniem, a zadanie uruchom we współrzędnych bezwzględnych.", Design, true, &["REQ-12-015", "REQ-12-016"], pattern_bed);
    add::<ViewParams, ViewResult>(r, "camera.calibrate_add", "Zdjęcie wzorca", "Robi zdjęcie wzorca i dodaje rozpoznane punkty do kalibracji. Potrzeba co najmniej 3 zdjęć pod różnymi kątami, najlepiej 8–12.", Design, false, &["REQ-12-012", "REQ-12-013", "REQ-12-014"], calibrate_add);
    add::<SolveParams, SolveResult>(r, "camera.calibrate_solve", "Policz kalibrację obiektywu", "Liczy obiektyw z zebranych zdjęć i podaje jakość: błąd w pikselach, pokrycie kadru, pochylenie wzorca i ocenę.", Config, false, &["REQ-12-012", "REQ-12-013", "REQ-12-014"], calibrate_solve);
    add::<ClearParams, NameResult>(
        r,
        "camera.calibrate_clear",
        "Wyczyść kalibrację",
        "Usuwa zebrane zdjęcia wzorca, a z lens także policzoną kalibrację i wyrównanie.",
        Config,
        false,
        &["REQ-12-012"],
        calibrate_clear,
    );
    add::<AlignParams, AlignResult>(r, "camera.align", "Wyrównaj kamerę punktami", "Wyrównuje kamerę do stołu punktami wskazanymi na zdjęciu wypalonego arkusza. Podaje błąd w mm.", Config, false, &["REQ-12-015"], camera_align);
    add::<AutoParams, AlignResult>(r, "camera.align_auto", "Wyrównaj kamerę znacznikami", "Rozpoznaje na zdjęciu wypalone znaczniki AprilTag albo ArUco i wyrównuje kamerę do stołu. Podaje błąd w mm.", Config, false, &["REQ-12-016"], align_auto);
    add::<OneParams, NameResult>(
        r,
        "camera.align_clear",
        "Usuń wyrównanie kamery",
        "Usuwa wyrównanie kamery do stołu; kalibracja obiektywu zostaje.",
        Config,
        false,
        &["REQ-12-015"],
        align_clear,
    );
}
