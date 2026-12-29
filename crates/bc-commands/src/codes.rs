//! Kody kreskowe, kody 2D i znaczniki jako polecenia (M4.5, ADR 0020 §2).

use bc_codes::{CodeError, CodeSpec, Symbology};
use bc_doc::data::Binding;
use bc_doc::{Document, Kind, LayerMode, LayerRole, ObjectId};
use bc_geom::{Affine, BezPath, Point, Rect};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::builtin::{created, ensure_in_range, finite};
use crate::edit::{add, check_unlocked, invalid};
use crate::text::some;
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

fn code_err(e: CodeError) -> CmdError {
    invalid(e.to_string())
}

fn spec_of(doc: &Document, id: ObjectId) -> Result<&CodeSpec, CmdError> {
    let o = doc
        .find(id)
        .ok_or_else(|| CmdError::new("not_found", format!("nie znaleziono obiektu {id}")))?;
    match &o.kind {
        Kind::Code { spec, .. } => Ok(spec),
        k => Err(invalid(format!(
            "obiekt {id} ({}) nie jest kodem",
            k.type_name()
        ))),
    }
}

/// Przekreślona ramka w miejscu obiektu, którego nie da się pokazać.
pub(crate) fn placeholder(w: f64, h: f64) -> BezPath {
    let mut p = bc_geom::rect_path(0.0, 0.0, w, h, 0.0);
    for (a, b) in [((0.0, 0.0), (w, h)), ((0.0, h), (w, 0.0))] {
        p.move_to(a);
        p.line_to(b);
    }
    p
}

/// Opis kodu z wstawionymi danymi; `None` = koniec danych.
pub(crate) fn resolved(
    doc: &Document,
    id: ObjectId,
    now: chrono::NaiveDateTime,
) -> Result<Option<CodeSpec>, CmdError> {
    let spec = spec_of(doc, id)?;
    let binding = doc.find(id).and_then(|o| o.data.as_deref());
    let data = match binding {
        None => return Ok(Some(spec.clone())),
        Some(b) => doc.data.fill(&spec.data, b.offset, now).map_err(invalid)?,
    };
    Ok(data.map(|data| CodeSpec {
        data,
        ..spec.clone()
    }))
}

/// Liczy kontury kodu. Kłopot z danymi zmiennymi nie jest błędem polecenia: w miejscu kodu
/// zostaje przekreślona ramka, a powód wraca jako tekst.
pub(crate) fn relay(
    doc: &mut Document,
    id: ObjectId,
    now: chrono::NaiveDateTime,
) -> Result<Option<String>, CmdError> {
    let bound = doc.find(id).is_some_and(|o| o.data.is_some());
    let laid = resolved(doc, id, now).and_then(|s| {
        s.map(|s| bc_codes::layout(&s).map_err(code_err))
            .transpose()
    });
    let (path, problem) = match laid {
        Ok(l) => (l.map(|l| l.path.to_svg()).unwrap_or_default(), None),
        Err(e) if bound => (placeholder(20.0, 20.0).to_svg(), Some(e.message)),
        Err(e) => return Err(e),
    };
    if let Some(Kind::Code { d, .. }) = doc.find_mut(id).map(|o| &mut o.kind) {
        *d = path;
    }
    Ok(problem)
}

// ---------- parametry ----------

macro_rules! with_look {
    ($(#[$m:meta])* struct $name:ident { $($head:tt)* }) => {
        $(#[$m])*
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        struct $name {
            $($head)*
            /// Moduł, mm: szerokość najwęższego paska albo bok kwadratu (domyślnie 0,5).
            #[serde(default)]
            module: Option<f64>,
            /// Wysokość pasków kodu 1D, mm (domyślnie 15).
            #[serde(default)]
            height: Option<f64>,
            /// Cicha strefa w modułach z każdej strony; null = wymagana przez kod.
            #[serde(default, deserialize_with = "some")]
            quiet: Option<Option<u32>>,
            /// Wypal tło zamiast ciemnych modułów (dla materiałów, które po wypaleniu jaśnieją).
            #[serde(default)]
            invert: Option<bool>,
            /// Kompensacja wypalenia: o ile mm cofa się każda krawędź; mniej niż pół modułu.
            #[serde(default)]
            compensation: Option<f64>,
            /// Korekcja błędów: QR L/M/Q/H, PDF417 0–8, Aztec 5–90 (%), MaxiCode tryb 4 albo 5; null = domyślna.
            #[serde(default, deserialize_with = "some")]
            correction: Option<Option<String>>,
            /// PDF417: liczba kolumn danych, 1–30; null = dobrana.
            #[serde(default, deserialize_with = "some")]
            columns: Option<Option<u32>>,
            /// Dopisz nieobowiązkową cyfrę kontrolną (Code 39, ITF, Codabar).
            #[serde(default)]
            check: Option<bool>,
            /// Rodzina znaczników: AprilTag 36h11, 36h10, 25h9, 16h5; ArUco 4x4, 5x5, 6x6, 7x7, aruco.
            #[serde(default, deserialize_with = "some")]
            family: Option<Option<String>>,
            /// Treść ma pola {nazwa} z danych zmiennych (data.info).
            #[serde(default)]
            variable: Option<bool>,
        }

        impl $name {
            fn apply(&self, s: &mut CodeSpec) {
                s.module = self.module.unwrap_or(s.module);
                s.height = self.height.unwrap_or(s.height);
                s.quiet = self.quiet.unwrap_or(s.quiet);
                s.invert = self.invert.unwrap_or(s.invert);
                s.compensation = self.compensation.unwrap_or(s.compensation);
                s.correction = self.correction.clone().unwrap_or(s.correction.take());
                s.columns = self.columns.unwrap_or(s.columns);
                s.check = self.check.unwrap_or(s.check);
                s.family = self.family.clone().unwrap_or(s.family.take());
            }
        }
    };
}

#[derive(Serialize, JsonSchema)]
struct WarningOut {
    /// layer_mode | small_module | quiet_zone
    code: &'static str,
    message: String,
}

#[derive(Serialize, JsonSchema)]
struct CodeResult {
    id: ObjectId,
    layer: u8,
    /// Rozmiar z cichą strefą, mm.
    size: [f64; 2],
    /// Moduły bez cichej strefy: szerokość i wysokość.
    modules: [u32; 2],
    /// Zakodowana treść z cyframi kontrolnymi; pusta = koniec danych.
    text: String,
    /// Dlaczego danych nie da się zakodować.
    problem: Option<String>,
    warnings: Vec<WarningOut>,
}

/// Warstwa dla kodów: istniejąca w trybie wypełnienia albo pierwsza wolna, przestawiona na
/// ten tryb. Warstwy z obiektami się nie zmieniają.
pub(crate) fn fill_layer(doc: &mut Document) -> u8 {
    let usable =
        |l: &&bc_doc::Layer| l.role == LayerRole::Cut && l.output && l.show && l.index != 0;
    if let Some(l) = doc
        .layers
        .iter()
        .find(|l| l.role == LayerRole::Cut && l.output && l.show && l.mode == LayerMode::Fill)
    {
        return l.index;
    }
    let used: std::collections::HashSet<u8> = doc.all_objects().iter().map(|o| o.layer).collect();
    let free = doc
        .layers
        .iter()
        .filter(usable)
        .find(|l| l.mode == LayerMode::Line && !used.contains(&l.index))
        .map(|l| l.index);
    match free {
        Some(i) => {
            if let Ok(l) = doc.layer_mut(i) {
                l.mode = LayerMode::Fill;
            }
            i
        }
        None => crate::images::shape_layer(doc),
    }
}

/// Prostokąt kodu z cichą strefą w układzie obiektu.
fn quiet_box(l: &bc_codes::Laid) -> Rect {
    Rect::new(0.0, 0.0, l.size[0], l.size[1])
}

/// Czy odcinek przechodzi przez wnętrze prostokąta (Liang–Barsky).
fn crosses(r: Rect, a: Point, b: Point) -> bool {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, d, lo, hi) in [(a.x, b.x - a.x, r.x0, r.x1), (a.y, b.y - a.y, r.y0, r.y1)] {
        if d.abs() < 1e-12 {
            if p <= lo || p >= hi {
                return false;
            }
        } else {
            let (u, v) = ((lo - p) / d, (hi - p) / d);
            t0 = t0.max(u.min(v));
            t1 = t1.min(u.max(v));
        }
    }
    t0 < t1
}

/// Obiekty, których kontur wchodzi w pole kodu.
fn intruders(doc: &Document, id: ObjectId, area: Rect) -> Result<Vec<ObjectId>, CmdError> {
    let a = doc.parent_affine(id).unwrap_or(Affine::IDENTITY)
        * doc.find(id).map_or(Affine::IDENTITY, |o| o.affine());
    if a.determinant().abs() < 1e-12 {
        return Ok(Vec::new());
    }
    let inv = a.inverse();
    let mut out = Vec::new();
    for (o, at) in doc.world_leaves()? {
        if o.id == id || o.helper || out.contains(&o.id) || !doc.layer(o.layer)?.output {
            continue;
        }
        let mut p = o.local_path()?;
        p.apply_affine(inv * at);
        if !bc_geom::bbox(&p).is_some_and(|b| b.overlaps(area)) {
            continue;
        }
        let hit = bc_geom::flatten(&p, 0.05)
            .iter()
            .any(|l| l.windows(2).any(|w| crosses(area, w[0], w[1])));
        if hit {
            out.push(o.id);
        }
    }
    Ok(out)
}

fn warnings(
    doc: &Document,
    id: ObjectId,
    spec: &CodeSpec,
    laid: &bc_codes::Laid,
) -> Result<Vec<WarningOut>, CmdError> {
    let mut out = Vec::new();
    let o = doc.find(id).expect("sprawdzony");
    let layer = doc.layer(o.layer)?;
    let filled = !matches!(layer.mode, LayerMode::Line | LayerMode::Image);
    if !filled {
        out.push(WarningOut {
            code: "layer_mode",
            message: format!(
                "warstwa {} tnie po linii — kod potrzebuje warstwy z wypełnieniem",
                layer.name
            ),
        });
    }
    let interval = layer.params.interval;
    let [a, b, ..] = o.transform;
    let module = spec.module * a.hypot(b);
    if filled && module < 2.0 * interval {
        out.push(WarningOut {
            code: "small_module",
            message: format!(
                "moduł {module:.2} mm to mniej niż dwa odstępy linii ({interval:.2} mm) — kod może być nieczytelny"
            ),
        });
    }
    let near = intruders(doc, id, quiet_box(laid))?;
    if !near.is_empty() {
        let ids: Vec<String> = near.iter().take(5).map(u64::to_string).collect();
        out.push(WarningOut {
            code: "quiet_zone",
            message: format!("w pole kodu wchodzą obiekty: {}", ids.join(", ")),
        });
    }
    Ok(out)
}

fn describe(s: &Session, id: ObjectId) -> Result<Value, CmdError> {
    let layer = s.doc.find(id).map_or(0, |o| o.layer);
    let mut out = CodeResult {
        id,
        layer,
        size: [0.0; 2],
        modules: [0; 2],
        text: String::new(),
        problem: None,
        warnings: Vec::new(),
    };
    match resolved(&s.doc, id, s.now()) {
        Ok(None) => {}
        Ok(Some(spec)) => match bc_codes::layout(&spec) {
            Ok(l) => {
                out.warnings = warnings(&s.doc, id, &spec, &l)?;
                (out.size, out.modules, out.text) = (l.size, l.modules, l.text);
            }
            Err(e) => out.problem = Some(e.to_string()),
        },
        Err(e) => out.problem = Some(e.message),
    }
    ok(out)
}

/// Włącza albo wyłącza pola danych w obiekcie.
pub(crate) fn set_variable(doc: &mut Document, id: ObjectId, on: Option<bool>) {
    let Some(o) = doc.find_mut(id) else { return };
    match on {
        Some(true) if o.data.is_none() => o.data = Some(Box::new(Binding::default())),
        Some(false) => o.data = None,
        _ => {}
    }
}

// ---------- code.add / code.set ----------

with_look! {
    struct AddParams {
        /// Rodzaj kodu (code.list).
        symbology: Symbology,
        /// Treść; dla AprilTag i ArUco numer znacznika; GS1 z nawiasami: (01)05901234123457(10)A1.
        data: String,
        /// Lewy dolny róg razem z cichą strefą, mm.
        #[serde(default)]
        x: f64,
        #[serde(default)]
        y: f64,
        /// Warstwa; brak = warstwa z wypełnieniem.
        #[serde(default)]
        layer: Option<u8>,
    }
}

/// Znacznik AprilTag 36h11 w wypełnieniu; `at` = lewy dolny róg z cichą strefą.
pub(crate) fn add_marker(
    s: &mut Session,
    layer: u8,
    number: usize,
    module: f64,
    at: (f64, f64),
) -> Result<ObjectId, CmdError> {
    let mut spec = CodeSpec::new(Symbology::AprilTag, &number.to_string());
    spec.module = module;
    spec.quiet = Some(1);
    spec.validate().map_err(code_err)?;
    let kind = Kind::Code {
        spec: Box::new(spec),
        d: String::new(),
    };
    let id = created(s, layer, kind)?["id"].as_u64().expect("id obiektu");
    s.doc.find_mut(id).expect("utworzony").transform = Affine::translate(at).as_coeffs();
    let now = s.now();
    relay(&mut s.doc, id, now)?;
    Ok(id)
}

fn code_add(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: AddParams = parse(p)?;
    let at = (finite("x", p.x)?, finite("y", p.y)?);
    let mut spec = CodeSpec::new(p.symbology, &p.data);
    p.apply(&mut spec);
    spec.validate().map_err(code_err)?;
    let layer = match p.layer {
        Some(l) => l,
        None => fill_layer(&mut s.doc),
    };
    let kind = Kind::Code {
        spec: Box::new(spec),
        d: String::new(),
    };
    let id = created(s, layer, kind)?["id"].as_u64().expect("id obiektu");
    s.doc.find_mut(id).expect("utworzony").transform = Affine::translate(at).as_coeffs();
    set_variable(&mut s.doc, id, p.variable);
    let now = s.now();
    relay(&mut s.doc, id, now)?;
    ensure_in_range(&s.doc, &[id])?;
    describe(s, id)
}

with_look! {
    struct SetParams {
        id: ObjectId,
        #[serde(default)]
        symbology: Option<Symbology>,
        #[serde(default)]
        data: Option<String>,
    }
}

fn code_set(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SetParams = parse(p)?;
    let mut spec = spec_of(&s.doc, p.id)?.clone();
    check_unlocked(&s.doc, &[p.id], false)?;
    if let Some(k) = p.symbology.filter(|k| *k != spec.symbology) {
        // ustawienia jednego rodzaju kodu nie mają znaczenia w innym
        spec = CodeSpec {
            symbology: k,
            quiet: None,
            correction: None,
            columns: None,
            check: false,
            family: None,
            ..spec
        };
    }
    if let Some(d) = &p.data {
        spec.data = d.clone();
    }
    p.apply(&mut spec);
    spec.validate().map_err(code_err)?;
    if let Some(Kind::Code { spec: old, .. }) = s.doc.find_mut(p.id).map(|o| &mut o.kind) {
        **old = spec;
    }
    set_variable(&mut s.doc, p.id, p.variable);
    let now = s.now();
    relay(&mut s.doc, p.id, now)?;
    ensure_in_range(&s.doc, &[p.id])?;
    describe(s, p.id)
}

// ---------- code.info ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IdParams {
    id: ObjectId,
}

#[derive(Serialize, JsonSchema)]
struct InfoResult {
    #[serde(flatten)]
    code: Value,
    /// Pełny opis z szablonem treści.
    spec: CodeSpec,
    variable: bool,
}

fn code_info(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: IdParams = parse(p)?;
    let spec = spec_of(&s.doc, p.id)?.clone();
    ok(InfoResult {
        code: describe(s, p.id)?,
        spec,
        variable: s.doc.find(p.id).is_some_and(|o| o.data.is_some()),
    })
}

// ---------- code.preview ----------

with_look! {
    struct PreviewParams {
        symbology: Symbology,
        data: String,
    }
}

#[derive(Serialize, JsonSchema)]
struct PreviewResult {
    /// Kontury w składni SVG, mm, oś Y w górę; (0, 0) = lewy dolny róg z cichą strefą.
    d: String,
    size: [f64; 2],
    modules: [u32; 2],
    text: String,
    /// Dlaczego kodu nie da się narysować.
    problem: Option<String>,
}

fn code_preview(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PreviewParams = parse(p)?;
    let mut spec = CodeSpec::new(p.symbology, &p.data);
    p.apply(&mut spec);
    let data = if p.variable == Some(true) {
        s.doc.data.fill(&spec.data, 0, s.now())
    } else {
        Ok(Some(spec.data.clone()))
    };
    let laid = data.and_then(|d| match d {
        None => Err("koniec danych".to_string()),
        Some(data) => bc_codes::layout(&CodeSpec { data, ..spec }).map_err(|e| e.to_string()),
    });
    ok(match laid {
        Ok(l) => PreviewResult {
            d: l.path.to_svg(),
            size: l.size,
            modules: l.modules,
            text: l.text,
            problem: None,
        },
        Err(e) => PreviewResult {
            d: String::new(),
            size: [0.0; 2],
            modules: [0; 2],
            text: String::new(),
            problem: Some(e),
        },
    })
}

// ---------- code.list ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Serialize, JsonSchema)]
struct SymbologyInfo {
    symbology: Symbology,
    name: &'static str,
    /// Kod z pasków: ma wysokość.
    linear: bool,
    /// Wymagana cicha strefa w modułach: lewa, prawa, góra i dół.
    quiet: [u32; 3],
    /// Wartości correction; pierwsza = domyślna.
    corrections: &'static [&'static str],
    /// Wartości family; pierwsza = domyślna.
    families: &'static [&'static str],
    /// Ma nieobowiązkową cyfrę kontrolną (check).
    optional_check: bool,
    /// Przykładowa treść.
    example: &'static str,
}

#[derive(Serialize, JsonSchema)]
struct ListResult {
    codes: Vec<SymbologyInfo>,
}

fn example(s: Symbology) -> &'static str {
    use Symbology as S;
    match s {
        S::Code128 => "BC-2026/001",
        S::Code39 | S::Code93 => "BC-2026",
        S::Ean8 => "5901234",
        S::Ean13 => "590123412345",
        S::UpcA => "03600029145",
        S::UpcE => "0123456",
        S::Itf => "12345678",
        S::Codabar => "A12345B",
        S::Gs1_128 | S::Gs1DataMatrix => "(01)05901234123457(10)A1",
        S::Qr | S::Aztec => "https://example.com",
        S::DataMatrix | S::Pdf417 | S::MaxiCode => "BURNCRAFT 2026",
        S::AprilTag | S::Aruco => "0",
    }
}

fn code_list(_: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    ok(ListResult {
        codes: Symbology::ALL
            .into_iter()
            .map(|s| SymbologyInfo {
                symbology: s,
                name: s.name(),
                linear: s.is_linear(),
                quiet: s.quiet_zone(),
                corrections: s.corrections(),
                families: s.families(),
                optional_check: s.optional_check(),
                example: example(s),
            })
            .collect(),
    })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<AddParams, CodeResult>(r, "code.add", "Dodaj kod", "Dodaje kod kreskowy, kod 2D (QR, Data Matrix, PDF417, Aztec, MaxiCode) albo znacznik AprilTag lub ArUco. Bez podanej warstwy trafia na warstwę z wypełnieniem. Rozmiar wynika z modułu i treści.", Design, true, &["REQ-02-016", "REQ-04-010", "REQ-05-037", "REQ-05-038", "REQ-05-039", "REQ-05-040", "REQ-05-041", "REQ-05-042", "REQ-05-043", "REQ-05-044", "REQ-05-045", "REQ-05-046", "REQ-05-047", "REQ-05-048", "REQ-05-049", "REQ-05-050", "REQ-05-051", "REQ-05-052", "REQ-05-053", "REQ-05-054", "REQ-15-034"], code_add);
    add::<SetParams, CodeResult>(
        r,
        "code.set",
        "Zmień kod",
        "Zmienia rodzaj, treść, moduł, cichą strefę, inwersję, kompensację i inne ustawienia kodu.",
        Design,
        true,
        &[
            "REQ-02-016",
            "REQ-05-036",
            "REQ-05-055",
            "REQ-05-056",
            "REQ-05-057",
            "REQ-05-058",
        ],
        code_set,
    );
    add::<IdParams, InfoResult>(r, "code.info", "Opis kodu", "Ustawienia, rozmiar i ostrzeżenia: warstwa bez wypełnienia, moduł za mały dla odstępu linii, obiekty w polu kodu.", Read, false, &["REQ-02-016", "REQ-05-055", "REQ-05-056"], code_info);
    add::<PreviewParams, PreviewResult>(
        r,
        "code.preview",
        "Podgląd kodu",
        "Rysuje kod bez zmiany projektu.",
        Read,
        false,
        &["REQ-04-010"],
        code_preview,
    );
    add::<NoParams, ListResult>(
        r,
        "code.list",
        "Rodzaje kodów",
        "Lista rodzajów kodów z ich ustawieniami i przykładową treścią.",
        Read,
        false,
        &["REQ-04-010"],
        code_list,
    );
}
