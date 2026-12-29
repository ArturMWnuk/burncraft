//! Print & Cut (M5.2, ADR 0023): znaczniki, pomiar ich położenia na maszynie i korekta zadania.
//!
//! Korekta nie zmienia projektu. Jest w sesji i wchodzi do każdego planu zadania, więc ramka,
//! podgląd, eksport i wypalanie używają tej samej geometrii.

use std::collections::BTreeMap;

use bc_camera::detect::tags;
use bc_camera::marks::{gray, spots};
use bc_camera::stock::Sheet;
use bc_doc::{Kind, ObjectId, StartFrom};
use bc_geom::register::{errors, fit, match_spots, parts, Model, Spot};
use bc_geom::{Affine, BezPath, Point};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::builtin::{created, default_layer, ensure_in_range, world_bbox};
use crate::camera::{document_markers, table, TableSource};
use crate::codes::{add_marker, fill_layer};
use crate::edit::{add, invalid};
use crate::machine::{head_position, profile_of, reg, with};
use crate::{ok, parse, schema_of, CmdError, Registry, SafetyTier, Session};

/// Tag obiektu, który jest znacznikiem.
pub const TAG: &str = "print-cut";
/// Błąd, od którego program ostrzega, mm.
const LARGE: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// Pozycja głowicy.
    Head,
    /// Czerwony punkt (głowica + przesunięcie z profilu).
    Pointer,
    /// Współrzędne podane ręcznie.
    Point,
    /// Rozpoznanie na obrazie z kamery.
    Camera,
}

#[derive(Debug, Clone, Copy)]
struct Measured {
    at: Point,
    via: Via,
}

/// Skąd wzięła się korekta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Marks,
    Material,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Origin::Marks => "Print & Cut",
            Origin::Material => "dopasowanie do materiału",
        }
    }
}

/// Czynna korekta położenia zadania.
#[derive(Debug, Clone)]
pub struct Registration {
    pub matrix: Affine,
    pub origin: Origin,
    pub points: usize,
    /// Średni i największy błąd, mm; `None` = nie da się zmierzyć.
    pub error: Option<[f64; 2]>,
}

/// Stan Print & Cut i materiału w bieżącej zakładce.
#[derive(Debug, Default)]
pub struct State {
    measured: BTreeMap<ObjectId, Measured>,
    pub active: Option<Registration>,
    /// Arkusze z ostatniego rozpoznania.
    pub sheets: Vec<Sheet>,
    /// Zapamiętane położenie arkusza.
    pub reference: Option<Sheet>,
}

/// Korekta działa tylko we współrzędnych bezwzględnych: przy innym starcie zadanie i tak
/// przesuwa się do głowicy albo do zera użytkownika.
pub(crate) fn check_start(s: &Session) -> Result<(), CmdError> {
    if s.doc.start.from == StartFrom::Absolute {
        return Ok(());
    }
    Err(CmdError::new(
        "invalid_state",
        "Print & Cut wymaga startu od współrzędnych bezwzględnych — zmień „Start od” w panelu Laser albo wyłącz korektę (pnc.clear)",
    ))
}

// ---------- znaczniki ----------

struct Mark {
    id: ObjectId,
    at: Point,
    size: f64,
    /// Rodzina i numer znacznika AprilTag albo ArUco.
    tag: Option<(String, usize)>,
}

fn marks(s: &Session) -> Vec<Mark> {
    let numbered = document_markers(&s.doc);
    s.doc
        .all_objects()
        .into_iter()
        .filter(|o| o.tags.iter().any(|t| t == TAG))
        .filter_map(|o| {
            if let Some((_, m)) = numbered.iter().find(|m| m.0 == o.id) {
                let c = m.corners;
                return Some(Mark {
                    id: o.id,
                    at: Point::new((c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0),
                    size: (c[1][0] - c[0][0]).hypot(c[1][1] - c[0][1]),
                    tag: Some((m.family.clone(), m.id)),
                });
            }
            let b = world_bbox(&s.doc, &[o.id]).ok()??;
            Some(Mark {
                id: o.id,
                at: b.center(),
                size: b.width().max(b.height()),
                tag: None,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum MarkKind {
    Cross,
    Dot,
    /// AprilTag 36h11 z numerem: kamera nie pomyli kolejności.
    Tag,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddParams {
    /// 2 = obrót i przesunięcie, 3 i 4 = także skala i skos; przy 4 znany jest błąd.
    #[serde(default = "four")]
    count: usize,
    #[serde(default = "tag")]
    kind: MarkKind,
    /// Rozmiar znacznika, mm (3–100, domyślnie 10).
    #[serde(default = "ten")]
    size: f64,
    /// Odstęp znaczników od grafiki, mm (0–200, domyślnie 5).
    #[serde(default = "five")]
    margin: f64,
}

fn four() -> usize {
    4
}
fn tag() -> MarkKind {
    MarkKind::Tag
}
fn ten() -> f64 {
    10.0
}
fn five() -> f64 {
    5.0
}

#[derive(Serialize, JsonSchema)]
struct IdsResult {
    ids: Vec<ObjectId>,
}

fn marks_add(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: AddParams = parse(p)?;
    if !(2..=4).contains(&p.count) {
        return Err(invalid("count: 2–4"));
    }
    if !(3.0..=100.0).contains(&p.size) || !(0.0..=200.0).contains(&p.margin) {
        return Err(invalid("size: 3–100 mm, margin: 0–200 mm"));
    }
    let old: Vec<ObjectId> = marks(s).iter().map(|m| m.id).collect();
    let art: Vec<ObjectId> = s
        .doc
        .objects
        .iter()
        .filter(|o| !o.helper && !old.contains(&o.id))
        .map(|o| o.id)
        .collect();
    let b = world_bbox(&s.doc, &art)?
        .ok_or_else(|| invalid("projekt jest pusty — najpierw wczytaj grafikę do wycięcia"))?;
    for id in old {
        s.doc.remove(id)?;
    }
    let module = p.size / 8.0;
    // znacznik z numerem ma dookoła cichą strefę
    let quiet = if p.kind == MarkKind::Tag { module } else { 0.0 };
    let half = p.size / 2.0;
    let out = p.margin + quiet + half;
    let (x0, y0, x1, y1) = (b.x0 - out, b.y0 - out, b.x1 + out, b.y1 + out);
    let corners = [(x0, y0), (x1, y1), (x1, y0), (x0, y1)];
    let layer = match p.kind {
        MarkKind::Cross => default_layer(),
        _ => fill_layer(&mut s.doc),
    };
    let mut ids = Vec::new();
    for (n, (x, y)) in corners.into_iter().take(p.count).enumerate() {
        let id = match p.kind {
            MarkKind::Tag => {
                let at = (x - half - quiet, y - half - quiet);
                add_marker(s, layer, n, module, at)?
            }
            _ => {
                let d = if p.kind == MarkKind::Cross {
                    let mut c = BezPath::new();
                    c.move_to((x - half, y));
                    c.line_to((x + half, y));
                    c.move_to((x, y - half));
                    c.line_to((x, y + half));
                    c
                } else {
                    bc_geom::ellipse_path(x, y, half, half)
                };
                created(s, layer, Kind::Path { d: d.to_svg() })?["id"]
                    .as_u64()
                    .expect("id obiektu")
            }
        };
        let o = s.doc.find_mut(id).expect("utworzony");
        // znacznik się drukuje, a nie wypala
        o.helper = true;
        o.tags = vec![TAG.into()];
        ids.push(id);
    }
    ensure_in_range(&s.doc, &ids)?;
    s.selection = ids.clone();
    s.pnc.measured.clear();
    ok(IdsResult { ids })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UseParams {
    /// Obiekty; brak = zaznaczenie.
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    /// false = obiekty przestają być znacznikami.
    #[serde(default = "yes")]
    on: bool,
}

fn yes() -> bool {
    true
}

fn mark_use(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: UseParams = parse(p)?;
    let ids = s.targets(&p.ids)?;
    for id in &ids {
        let o = s
            .doc
            .find_mut(*id)
            .ok_or_else(|| CmdError::new("not_found", format!("nie ma obiektu {id}")))?;
        o.tags.retain(|t| t != TAG);
        o.helper = p.on;
        if p.on {
            o.tags.push(TAG.into());
        } else {
            s.pnc.measured.remove(id);
        }
    }
    ok(IdsResult { ids })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveParams {
    /// Plik docelowy .svg.
    path: String,
}

#[derive(Serialize, JsonSchema)]
struct SaveResult {
    path: String,
    marks: usize,
}

/// Czarne znaczniki do wydruku na stronie wielkości obszaru roboczego: wystarczy położyć je na
/// grafice w programie do druku w punkcie (0, 0).
fn marks_save(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: SaveParams = parse(p)?;
    if !p.path.to_lowercase().ends_with(".svg") {
        return Err(invalid("path: plik z rozszerzeniem .svg"));
    }
    let m = marks(s);
    if m.is_empty() {
        return Err(no_marks());
    }
    let (w, h) = (s.doc.workspace.width, s.doc.workspace.height);
    let mut body = String::new();
    for k in &m {
        for (o, a) in s.doc.leaves_of(k.id)? {
            let mut d = o.local_path()?;
            // w SVG oś Y biegnie w dół
            d.apply_affine(Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, h]) * a);
            let look = if bc_geom::subpaths(&d).iter().all(bc_geom::is_closed) {
                "fill=\"#000\" fill-rule=\"evenodd\""
            } else {
                "fill=\"none\" stroke=\"#000\" stroke-width=\"0.5\""
            };
            body += &format!("<path d=\"{}\" {look}/>\n", d.to_svg());
        }
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n{body}</svg>\n"
    );
    std::fs::write(&p.path, svg)
        .map_err(|e| CmdError::new("failed", format!("{}: {e}", p.path)))?;
    ok(SaveResult {
        path: p.path,
        marks: m.len(),
    })
}

fn no_marks() -> CmdError {
    CmdError::new(
        "invalid_state",
        "projekt nie ma znaczników — dodaj je (pnc.marks_add) albo wskaż własne (pnc.mark_use)",
    )
}

// ---------- pomiar ----------

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MeasureParams {
    /// Znacznik (id obiektu).
    mark: ObjectId,
    /// head = głowica stoi nad znacznikiem, pointer = świeci na niego czerwony punkt, point = współrzędne z pola at.
    from: Via,
    /// Położenie znacznika na stole [x, y], mm (tylko from = point).
    #[serde(default)]
    at: Option<[f64; 2]>,
}

fn find(s: &Session, id: ObjectId) -> Result<Mark, CmdError> {
    marks(s)
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| CmdError::new("not_found", format!("obiekt {id} nie jest znacznikiem")))
}

fn measure(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: MeasureParams = parse(p)?;
    find(s, p.mark)?;
    check_start(s)?;
    let at = match (p.from, p.at) {
        (Via::Point, Some(a)) if a.iter().all(|v| v.is_finite() && v.abs() < 1e5) => a,
        (Via::Point, _) => return Err(invalid("at: położenie znacznika [x, y] w mm")),
        (_, Some(_)) => return Err(invalid("at: tylko z from = point")),
        (Via::Head, None) => head_position(s)?,
        (Via::Pointer, None) => {
            let h = head_position(s)?;
            let o = profile_of(s, &None)?.pointer_offset;
            [h[0] + o[0], h[1] + o[1]]
        }
        (Via::Camera, None) => {
            return Err(invalid("from: camera ustawia polecenie pnc.detect"));
        }
    };
    s.pnc.measured.insert(
        p.mark,
        Measured {
            at: Point::new(at[0], at[1]),
            via: p.from,
        },
    );
    ok(status_of(s))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ForgetParams {
    /// Znacznik (id obiektu); brak = wszystkie.
    #[serde(default)]
    mark: Option<ObjectId>,
}

fn forget(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ForgetParams = parse(p)?;
    match p.mark {
        Some(m) => {
            s.pnc.measured.remove(&m);
        }
        None => s.pnc.measured.clear(),
    }
    ok(status_of(s))
}

/// Przewidywane położenie znacznika na stole: z czynnej korekty, a bez niej z już zmierzonych.
fn guess(s: &Session, all: &[Mark], m: &Mark) -> Point {
    if let Some(r) = &s.pnc.active {
        return r.matrix * m.at;
    }
    let known = pairs(s, all);
    match known[..] {
        [] => m.at,
        [(a, b)] => m.at + (b - a),
        _ => fit(&known, Model::Rigid).map_or(m.at, |t| t * m.at),
    }
}

fn pairs(s: &Session, all: &[Mark]) -> Vec<(Point, Point)> {
    all.iter()
        .filter_map(|m| s.pnc.measured.get(&m.id).map(|k| (m.at, k.at)))
        .collect()
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GoParams {
    /// Znacznik (id obiektu).
    mark: ObjectId,
    /// true = w znacznik ma trafić czerwony punkt, a nie wiązka.
    #[serde(default)]
    pointer: bool,
}

fn go(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: GoParams = parse(p)?;
    check_start(s)?;
    let all = marks(s);
    let m = find(s, p.mark)?;
    let mut to = guess(s, &all, &m);
    if p.pointer {
        let o = profile_of(s, &None)?.pointer_offset;
        to -= bc_geom::Vec2::new(o[0], o[1]);
    }
    let (w, h) = (s.doc.workspace.width, s.doc.workspace.height);
    if !(0.0..=w).contains(&to.x) || !(0.0..=h).contains(&to.y) {
        return Err(CmdError::new(
            "invalid_state",
            format!(
                "znacznik wypada poza obszarem roboczym ({:.1}, {:.1}) — najedź na niego ręcznie",
                to.x, to.y
            ),
        ));
    }
    with(s, &None, |d| d.move_to(Some(to.x), Some(to.y), None, None))?;
    ok(json!({ "x": to.x, "y": to.y }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PointerParams {
    on: bool,
}

fn pointer(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: PointerParams = parse(p)?;
    let prof = profile_of(s, &None)?;
    let text = if p.on {
        prof.pointer_on
    } else {
        prof.pointer_off
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return Err(CmdError::new(
            "invalid_state",
            "profil urządzenia nie ma poleceń czerwonego punktu — wpisz je w ustawieniach urządzenia",
        ));
    }
    with(s, &None, |d| {
        for l in lines {
            d.raw(l)?;
        }
        Ok(())
    })?;
    ok(json!({ "on": p.on }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DetectParams {
    /// Nazwa kamery; brak = wszystkie wyrównane kamery nakładki.
    #[serde(default)]
    camera: Option<String>,
    /// camera = nowe zdjęcie, overlay = obraz stołu, który już jest pod projektem (np. ze skanowania).
    #[serde(default)]
    source: TableSource,
    /// Grubość materiału na stole, mm (0–300); wymaga kalibracji obiektywu.
    #[serde(default)]
    height: f64,
}

#[derive(Serialize, JsonSchema)]
struct DetectResult {
    /// Rozpoznane znaczniki (id obiektów).
    found: Vec<ObjectId>,
    missing: Vec<ObjectId>,
    /// Układ znaczników pasuje też po obrocie; przyjęto najmniejszy obrót.
    ambiguous: bool,
    status: Status,
}

fn detect(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: DetectParams = parse(p)?;
    check_start(s)?;
    let all = marks(s);
    if all.is_empty() {
        return Err(no_marks());
    }
    let (img, bed) = table(s, p.camera.as_deref(), p.source, p.height)?;
    let mm = |q: [f64; 2]| {
        Point::new(
            bed.bbox[0] + q[0] / bed.px_per_mm,
            bed.bbox[3] - q[1] / bed.px_per_mm,
        )
    };
    let mut hits: Vec<(ObjectId, Point)> = Vec::new();
    let mut families: Vec<&str> = all
        .iter()
        .filter_map(|m| m.tag.as_ref().map(|t| t.0.as_str()))
        .collect();
    families.sort_unstable();
    families.dedup();
    if !families.is_empty() {
        let seen = tags(&gray(&img), &families);
        for m in &all {
            let Some((family, id)) = &m.tag else { continue };
            let same = |f: &str, n: usize| f == family && n == *id;
            let mut t = seen.iter().filter(|t| same(&t.family, t.id));
            let twice = all
                .iter()
                .filter(|o| o.tag.as_ref().is_some_and(|t| same(&t.0, t.1)))
                .count()
                > 1;
            // numer użyty dwa razy nie wskazuje jednego miejsca
            if let (Some(t), None, false) = (t.next(), t.next(), twice) {
                // przecięcie przekątnych jest środkiem także w perspektywie
                let c = t.corners.map(mm);
                let (d1, d2) = (c[2] - c[0], c[3] - c[1]);
                let k = (c[1] - c[0]).cross(d2) / d1.cross(d2);
                hits.push((m.id, c[0] + d1 * k));
            }
        }
    }
    let plain: Vec<&Mark> = all.iter().filter(|m| m.tag.is_none()).collect();
    let mut ambiguous = false;
    if !plain.is_empty() {
        let design: Vec<Spot> = plain
            .iter()
            .map(|m| Spot {
                at: m.at,
                size: m.size,
            })
            .collect();
        let sizes = design.iter().map(|d| d.size);
        let (lo, hi) = (
            sizes.clone().fold(f64::MAX, f64::min) * 0.7,
            sizes.fold(0.0, f64::max) * 1.4,
        );
        let mut seen: Vec<Spot> = spots(&img)
            .into_iter()
            .map(|k| Spot {
                at: mm(k.at),
                size: k.size / bed.px_per_mm,
            })
            .filter(|k| (lo..=hi).contains(&k.size))
            .collect();
        seen.truncate(200);
        if let Some(r) = match_spots(&design, &seen) {
            ambiguous = r.ambiguous;
            for (m, f) in plain.iter().zip(r.found) {
                if let Some(f) = f {
                    hits.push((m.id, seen[f].at));
                }
            }
        }
    }
    if hits.len() < 2 {
        return Err(CmdError::new(
            "not_found",
            format!(
                "na obrazie widać {} z {} znaczników, a potrzeba co najmniej 2 — popraw światło, sprawdź, czy arkusz jest w kadrze, albo zmierz je głowicą",
                hits.len(),
                all.len()
            ),
        ));
    }
    s.pnc.measured.clear();
    for (id, at) in &hits {
        s.pnc.measured.insert(
            *id,
            Measured {
                at: *at,
                via: Via::Camera,
            },
        );
    }
    let has = |m: &&Mark| hits.iter().any(|h| h.0 == m.id);
    ok(DetectResult {
        found: all.iter().filter(has).map(|m| m.id).collect(),
        missing: all.iter().filter(|m| !has(m)).map(|m| m.id).collect(),
        ambiguous,
        status: status_of(s),
    })
}

// ---------- korekta ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Mode {
    /// 2 znaczniki: obrót i przesunięcie; 3 i więcej: także skala i skos.
    Auto,
    /// Obrót i przesunięcie.
    Rigid,
    /// Obrót, przesunięcie i skala.
    Similarity,
    /// Obrót, przesunięcie, skala każdej osi i skos (od 3 znaczników).
    Affine,
}

fn auto() -> Mode {
    Mode::Auto
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApplyParams {
    #[serde(default = "auto")]
    mode: Mode,
}

fn apply(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ApplyParams = parse(p)?;
    check_start(s)?;
    let known = pairs(s, &marks(s));
    let model = match p.mode {
        Mode::Auto if known.len() < 3 => Model::Rigid,
        Mode::Auto | Mode::Affine => Model::Affine,
        Mode::Rigid => Model::Rigid,
        Mode::Similarity => Model::Similarity,
    };
    if known.len() < model.min_points() {
        return Err(CmdError::new(
            "invalid_state",
            format!(
                "zmierzono {} znaczników, a potrzeba co najmniej {}",
                known.len(),
                model.min_points()
            ),
        ));
    }
    let matrix = fit(&known, model).ok_or_else(|| {
        invalid("znaczniki nie wyznaczają położenia: leżą na jednej prostej, powtarzają się albo zmierzono je w złej kolejności")
    })?;
    let k = parts(matrix);
    if k.scale.iter().any(|v| !(0.8..=1.25).contains(v)) || k.skew.abs() > 15.0 {
        return Err(invalid(format!(
            "wynik jest nieprawdopodobny (skala {:.2} × {:.2}, skos {:.1}°) — sprawdź kolejność i pomiar znaczników",
            k.scale[0], k.scale[1], k.skew
        )));
    }
    let e = errors(matrix, &known);
    let rms = (e.iter().map(|v| v * v).sum::<f64>() / e.len() as f64).sqrt();
    s.pnc.active = Some(Registration {
        matrix,
        origin: Origin::Marks,
        points: known.len(),
        error: model
            .measures(known.len())
            .then(|| [rms, e.iter().copied().fold(0.0, f64::max)]),
    });
    ok(status_of(s))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

fn clear(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    s.pnc.active = None;
    ok(status_of(s))
}

// ---------- stan ----------

#[derive(Serialize, JsonSchema)]
struct MarkInfo {
    mark: ObjectId,
    /// Rodzina i numer znacznika, np. „36h11 #2”.
    tag: Option<String>,
    /// Położenie w projekcie, mm.
    design: [f64; 2],
    size: f64,
    /// Zmierzone położenie na stole, mm.
    measured: Option<[f64; 2]>,
    via: Option<Via>,
    /// Przewidywane położenie na stole, mm.
    expected: [f64; 2],
    /// Odległość pomiaru od położenia po korekcie, mm.
    error: Option<f64>,
}

#[derive(Serialize, JsonSchema)]
pub(crate) struct Active {
    origin: Origin,
    points: usize,
    /// [a, b, c, d, e, f] jak w SVG.
    matrix: [f64; 6],
    /// Obrót, stopnie.
    rotation: f64,
    scale: [f64; 2],
    /// Odchylenie osi od kąta prostego, stopnie.
    skew: f64,
    /// Przesunięcie punktu (0, 0) projektu, mm.
    shift: [f64; 2],
    /// Przesunięcie środka projektu, mm.
    moved: [f64; 2],
    /// Średni i największy błąd, mm; null, gdy nie da się go zmierzyć.
    rms: Option<f64>,
    max: Option<f64>,
    /// few_points: błędu nie da się zmierzyć; large_error: ponad 0,5 mm; scale: skala różna od 1 o ponad 2%; skew: skos ponad 1°; start: zmieniono „Start od”, więc zadanie nie ruszy.
    warnings: Vec<&'static str>,
}

#[derive(Serialize, JsonSchema)]
pub(crate) struct Status {
    marks: Vec<MarkInfo>,
    active: Option<Active>,
}

/// Środek tego, co zostanie wypalone; pusty projekt: środek obszaru roboczego.
fn middle(s: &Session) -> Point {
    let art = s.doc.objects.iter().filter(|o| !o.helper);
    let ids: Vec<ObjectId> = art.map(|o| o.id).collect();
    let b = world_bbox(&s.doc, &ids).ok().flatten();
    let w = &s.doc.workspace;
    b.map_or(Point::new(w.width / 2.0, w.height / 2.0), |b| b.center())
}

pub(crate) fn status_of(s: &Session) -> Status {
    let all = marks(s);
    Status {
        marks: all
            .iter()
            .map(|m| {
                let k = s.pnc.measured.get(&m.id);
                let e = guess(s, &all, m);
                MarkInfo {
                    mark: m.id,
                    tag: m.tag.as_ref().map(|t| format!("{} #{}", t.0, t.1)),
                    design: [m.at.x, m.at.y],
                    size: m.size,
                    measured: k.map(|k| [k.at.x, k.at.y]),
                    via: k.map(|k| k.via),
                    expected: [e.x, e.y],
                    error: match (&s.pnc.active, k) {
                        (Some(r), Some(k)) if r.origin == Origin::Marks => {
                            Some((r.matrix * m.at).distance(k.at))
                        }
                        _ => None,
                    },
                }
            })
            .collect(),
        active: s.pnc.active.as_ref().map(|r| {
            let p = parts(r.matrix);
            let c = middle(s);
            let to = r.matrix * c;
            let mut warnings = Vec::new();
            match r.error {
                None => warnings.push("few_points"),
                Some([_, m]) if m > LARGE => warnings.push("large_error"),
                Some(_) => {}
            }
            if p.scale.iter().any(|v| (v - 1.0).abs() > 0.02) {
                warnings.push("scale");
            }
            if p.skew.abs() > 1.0 {
                warnings.push("skew");
            }
            if check_start(s).is_err() {
                warnings.push("start");
            }
            Active {
                origin: r.origin,
                points: r.points,
                matrix: r.matrix.as_coeffs(),
                rotation: p.rotation,
                scale: p.scale,
                skew: p.skew,
                shift: p.shift,
                moved: [to.x - c.x, to.y - c.y],
                rms: r.error.map(|e| e[0]),
                max: r.error.map(|e| e[1]),
                warnings,
            }
        }),
    }
}

fn status(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    ok(status_of(s))
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<AddParams, IdsResult>(r, "pnc.marks_add", "Dodaj znaczniki Print & Cut", "Dodaje 2–4 znaczniki wokół projektu (zastępuje poprzednie). Drukuje się je razem z grafiką; laser ich nie wypala. Rodzaj tag (AprilTag z numerem) jest najpewniejszy dla kamery, cross jest najwygodniejszy do celowania głowicą.", Design, true, &["REQ-11-012", "REQ-11-013"], marks_add);
    add::<UseParams, IdsResult>(
        r,
        "pnc.mark_use",
        "Użyj jako znacznika",
        "Zaznaczone obiekty stają się znacznikami Print & Cut (liczy się ich środek) i nie są wypalane; on = false to cofa.",
        Design,
        true,
        &["REQ-11-012", "REQ-11-013"],
        mark_use,
    );
    add::<SaveParams, SaveResult>(r, "pnc.marks_save", "Zapisz znaczniki do druku", "Zapisuje same znaczniki do pliku SVG w skali 1:1, na stronie wielkości obszaru roboczego, do dołożenia do wydruku.", Design, false, &["REQ-11-012", "REQ-11-013"], marks_save);
    add::<NoParams, Status>(
        r,
        "pnc.status",
        "Stan Print & Cut",
        "Znaczniki z pomiarami oraz czynna korekta: obrót, skala, skos i błąd w mm.",
        Read,
        false,
        &["REQ-11-012", "REQ-11-013"],
        status,
    );
    add::<MeasureParams, Status>(r, "pnc.measure", "Zmierz znacznik", "Zapisuje położenie znacznika na stole: spod głowicy (head), spod czerwonego punktu (pointer) albo z podanych współrzędnych (point).", Design, false, &["REQ-11-012", "REQ-11-013", "REQ-11-015"], measure);
    add::<ForgetParams, Status>(
        r,
        "pnc.forget",
        "Zapomnij pomiar",
        "Usuwa pomiar znacznika albo wszystkie pomiary. Czynna korekta zostaje.",
        Design,
        false,
        &["REQ-11-012"],
        forget,
    );
    add::<DetectParams, DetectResult>(r, "pnc.detect", "Znajdź znaczniki kamerą", "Rozpoznaje znaczniki projektu na obrazie stołu i zapisuje ich położenie. Potem użyj pnc.apply.", Design, false, &["REQ-11-014", "REQ-12-025"], detect);
    add::<ApplyParams, Status>(r, "pnc.apply", "Zastosuj Print & Cut", "Liczy korektę ze zmierzonych znaczników. Od tej chwili ramka, podgląd, eksport i zadanie są przesunięte, obrócone i przeskalowane tak, żeby trafiły w wydruk. Projekt się nie zmienia.", Design, false, &["REQ-11-012", "REQ-11-013", "REQ-11-014", "REQ-11-015"], apply);
    add::<NoParams, Status>(
        r,
        "pnc.clear",
        "Wyłącz korektę położenia",
        "Wyłącza korektę Print & Cut albo dopasowanie do materiału. Pomiary zostają.",
        Design,
        false,
        &["REQ-11-012"],
        clear,
    );
    reg(r, "pnc.go", "Jedź do znacznika", "Przesuwa głowicę (albo czerwony punkt) tam, gdzie powinien być znacznik: z korekty, a bez niej z już zmierzonych znaczników.", Motion, true, schema_of::<GoParams>(), &["REQ-11-012", "REQ-11-015"], go);
    reg(
        r,
        "pnc.pointer",
        "Czerwony punkt",
        "Włącza albo wyłącza czerwony punkt poleceniami z profilu urządzenia.",
        Motion,
        true,
        schema_of::<PointerParams>(),
        &["REQ-11-015"],
        pointer,
    );
}
