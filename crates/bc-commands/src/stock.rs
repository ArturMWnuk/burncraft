//! Materiał na stole (M5.2, ADR 0023): obrys arkusza z obrazu stołu, wcześniej wycięte miejsca,
//! śledzenie przesunięcia i sprawdzenie, czy projekt mieści się na materiale.

use bc_camera::stock::{sheets, track, Moved, Options, Sheet};
use bc_doc::{Kind, LayerRole, ObjectId, T2_INDEX};
use bc_geom::{Affine, Point};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::builtin::created;
use crate::camera::{empty_bed, remember_empty, table, TableSource};
use crate::edit::{add, invalid};
use crate::pnc::{check_start, status_of, Origin, Registration, Status};
use crate::{ok, parse, CmdError, Registry, SafetyTier, Session};

fn look(
    s: &mut Session,
    camera: Option<&str>,
    source: TableSource,
    height: f64,
    o: &Options,
) -> Result<Vec<Sheet>, CmdError> {
    let (img, bed) = table(s, camera, source, height)?;
    let empty = empty_bed(s);
    let found = sheets(&img, empty.as_deref(), bed, o)?;
    s.pnc.sheets = found.clone();
    Ok(found)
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
    /// Najmniejszy arkusz, mm² (domyślnie 400).
    #[serde(default)]
    min_area: Option<f64>,
    /// Najmniejsze wycięte miejsce, mm² (domyślnie 25).
    #[serde(default)]
    min_hole: Option<f64>,
    /// Wygładzenie faktury stołu, mm (0–20, domyślnie 1).
    #[serde(default)]
    smooth: Option<f64>,
}

#[derive(Serialize, JsonSchema)]
struct DetectResult {
    /// Arkusze od największego.
    sheets: Vec<Sheet>,
    /// Czy zapamiętano pusty stół do porównania.
    empty_bed: bool,
}

fn detect(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: DetectParams = parse(p)?;
    let d = Options::default();
    let o = Options {
        min_area: p.min_area.unwrap_or(d.min_area),
        min_hole: p.min_hole.unwrap_or(d.min_hole),
        smooth: p.smooth.unwrap_or(d.smooth),
    };
    if !(1.0..=1e7).contains(&o.min_area) || !(1.0..=1e7).contains(&o.min_hole) {
        return Err(invalid("min_area, min_hole: 1–10 000 000 mm²"));
    }
    if !(0.0..=20.0).contains(&o.smooth) {
        return Err(invalid("smooth: 0–20 mm"));
    }
    ok(DetectResult {
        sheets: look(s, p.camera.as_deref(), p.source, p.height, &o)?,
        empty_bed: empty_bed(s).is_some(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EmptyParams {
    /// Nazwa kamery; brak = wszystkie wyrównane kamery nakładki.
    #[serde(default)]
    camera: Option<String>,
    #[serde(default)]
    source: TableSource,
    /// true = zapomnij obraz pustego stołu.
    #[serde(default)]
    clear: bool,
}

#[derive(Serialize, JsonSchema)]
struct EmptyResult {
    empty_bed: bool,
}

fn empty(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: EmptyParams = parse(p)?;
    let img = if p.clear {
        None
    } else {
        Some(table(s, p.camera.as_deref(), p.source, 0.0)?.0)
    };
    remember_empty(s, img);
    ok(EmptyResult {
        empty_bed: !p.clear,
    })
}

fn largest(s: &Session) -> Result<&Sheet, CmdError> {
    s.pnc
        .sheets
        .first()
        .ok_or_else(|| CmdError::new("invalid_state", "najpierw znajdź materiał (stock.detect)"))
}

fn whole(k: &Sheet) -> Result<(), CmdError> {
    if k.clipped {
        return Err(CmdError::new(
            "invalid_state",
            "arkusz wychodzi poza obraz stołu, więc jego położenie nie jest pewne — przesuń go w pole widzenia kamery",
        ));
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Serialize, JsonSchema)]
struct IdsResult {
    ids: Vec<ObjectId>,
}

/// Obrysy jako obiekty pomocnicze; przy czynnej korekcie tam, gdzie arkusz leży względem
/// projektu.
fn add_outline(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    largest(s)?;
    let back = s
        .pnc
        .active
        .as_ref()
        .map_or(Affine::IDENTITY, |r| r.matrix.inverse());
    let mut ids = Vec::new();
    for k in s.pnc.sheets.clone() {
        let mut path = bc_geom::BezPath::new();
        for ring in std::iter::once(&k.outline).chain(&k.holes) {
            let pts: Vec<Point> = ring.iter().map(|q| back * Point::new(q[0], q[1])).collect();
            path.extend(bc_geom::polyline_path(&pts, true));
        }
        let id = created(s, T2_INDEX, Kind::Path { d: path.to_svg() })?["id"]
            .as_u64()
            .expect("id obiektu");
        s.doc.find_mut(id).expect("utworzony").helper = true;
        ids.push(id);
    }
    s.selection = ids.clone();
    ok(IdsResult { ids })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReferenceParams {
    /// true = zapomnij zapamiętany arkusz.
    #[serde(default)]
    clear: bool,
}

#[derive(Serialize, JsonSchema)]
struct ReferenceResult {
    /// Zapamiętany arkusz albo null.
    reference: Option<Sheet>,
}

fn reference(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: ReferenceParams = parse(p)?;
    if p.clear {
        s.pnc.reference = None;
    } else {
        let k = largest(s)?.clone();
        whole(&k)?;
        // projekt leży teraz na arkuszu z uwzględnieniem czynnej korekty
        s.pnc.reference = Some(match &s.pnc.active {
            Some(r) => moved(&k, r.matrix.inverse()),
            None => k,
        });
    }
    ok(ReferenceResult {
        reference: s.pnc.reference.clone(),
    })
}

fn moved(k: &Sheet, m: Affine) -> Sheet {
    let at = |q: &[f64; 2]| {
        let p = m * Point::new(q[0], q[1]);
        [p.x, p.y]
    };
    let mut k = k.clone();
    k.outline = k.outline.iter().map(at).collect();
    k.holes = k.holes.iter().map(|h| h.iter().map(at).collect()).collect();
    k.rect.corners = k.rect.corners.map(|c| at(&c));
    k.rect.angle += bc_geom::register::parts(m).rotation;
    k
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum FollowTo {
    /// Arkusz zapamiętany przez stock.reference: projekt idzie za nim.
    Reference,
    /// Zero projektu (0, 0) trafia w lewy dolny róg prostokątnego arkusza, a oś X idzie wzdłuż dolnej krawędzi.
    Corner,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FollowParams {
    to: FollowTo,
    /// Nazwa kamery; brak = wszystkie wyrównane kamery nakładki.
    #[serde(default)]
    camera: Option<String>,
    #[serde(default)]
    source: TableSource,
    /// Grubość materiału na stole, mm (0–300); wymaga kalibracji obiektywu.
    #[serde(default)]
    height: f64,
}

#[derive(Serialize, JsonSchema)]
struct FollowResult {
    sheet: Sheet,
    /// Obrys pasuje też po obrocie; przyjęto najmniejszy obrót.
    ambiguous: bool,
    status: Status,
}

fn follow(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: FollowParams = parse(p)?;
    check_start(s)?;
    let from = match p.to {
        FollowTo::Reference => Some(s.pnc.reference.clone().ok_or_else(|| {
            CmdError::new(
                "invalid_state",
                "nie ma zapamiętanego arkusza — znajdź materiał i użyj stock.reference",
            )
        })?),
        FollowTo::Corner => None,
    };
    let found = look(
        s,
        p.camera.as_deref(),
        p.source,
        p.height,
        &Options::default(),
    )?;
    let (sheet, m) = match from {
        Some(from) => {
            let mut best: Option<(Sheet, Moved)> = None;
            let mut fail = None;
            for k in found {
                match track(&from, &k) {
                    Ok(m) if best.as_ref().is_none_or(|b| m.rms < b.1.rms) => best = Some((k, m)),
                    Ok(_) => {}
                    // powód dotyczy największego arkusza
                    Err(e) => fail = fail.or(Some(e)),
                }
            }
            match (best, fail) {
                (Some(b), _) => b,
                (None, Some(e)) => return Err(e.into()),
                (None, None) => return Err(invalid("brak arkusza")),
            }
        }
        None => {
            let k = found
                .into_iter()
                .next()
                .expect("sheets zwraca co najmniej jeden");
            if !k.rectangular {
                return Err(CmdError::new(
                    "invalid_state",
                    "arkusz nie jest prostokątny, więc nie ma jednoznacznego rogu — zapamiętaj arkusz i śledź jego przesunięcie",
                ));
            }
            let c = k.rect.corners[0];
            let matrix =
                Affine::translate((c[0], c[1])) * Affine::rotate(k.rect.angle.to_radians());
            (
                k,
                Moved {
                    matrix,
                    rms: f64::NAN,
                    ambiguous: false,
                },
            )
        }
    };
    whole(&sheet)?;
    s.pnc.active = Some(Registration {
        matrix: m.matrix,
        origin: Origin::Material,
        points: sheet.outline.len(),
        error: m.rms.is_finite().then_some([m.rms, m.rms]),
    });
    ok(FollowResult {
        sheet,
        ambiguous: m.ambiguous,
        status: status_of(s),
    })
}

#[derive(Serialize, JsonSchema)]
struct CheckResult {
    /// Czy cały projekt leży na materiale.
    fits: bool,
    /// Obiekty, które wychodzą poza arkusz albo wchodzą w wycięte miejsce.
    outside: Vec<ObjectId>,
}

fn check(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let NoParams {} = parse(p)?;
    largest(s)?;
    let m = s.pnc.active.as_ref().map_or(Affine::IDENTITY, |r| r.matrix);
    let mut outside: Vec<ObjectId> = Vec::new();
    for (o, a) in s.doc.world_leaves()? {
        let l = s.doc.layer(o.layer)?;
        if o.helper || !o.visible || !l.output || l.role != LayerRole::Cut {
            continue;
        }
        let mut path = o.local_path()?;
        path.apply_affine(m * a);
        // jeden obiekt musi leżeć w całości na jednym arkuszu
        let on = s.pnc.sheets.iter().any(|k| {
            bc_geom::flatten(&path, 0.1).iter().all(|line| {
                line.iter().all(|q| k.covers([q.x, q.y]))
                    && line.windows(2).all(|w| {
                        let n = w[0].distance(w[1]).ceil().min(1e4) as usize;
                        (1..n).all(|i| {
                            let q = w[0].lerp(w[1], i as f64 / n as f64);
                            k.covers([q.x, q.y])
                        })
                    })
            })
        });
        if !on && outside.last() != Some(&o.id) {
            outside.push(o.id);
        }
    }
    ok(CheckResult {
        fits: outside.is_empty(),
        outside,
    })
}

pub(crate) fn register_all(r: &mut Registry) {
    use SafetyTier::*;
    add::<DetectParams, DetectResult>(r, "stock.detect", "Znajdź materiał", "Rozpoznaje arkusze na obrazie stołu: obrys, prostokąt z obrotem i wcześniej wycięte miejsca, w mm. Materiał musi różnić się barwą od stołu.", Read, false, &["REQ-12-024", "REQ-12-026", "REQ-15-077"], detect);
    add::<EmptyParams, EmptyResult>(r, "stock.empty", "Zapamiętaj pusty stół", "Zapisuje obraz stołu bez materiału. Porównanie z nim usuwa wpływ nierównego światła i wzoru stołu. Obraz znika po zamknięciu programu.", Design, false, &["REQ-12-024", "REQ-12-026"], empty);
    add::<NoParams, IdsResult>(
        r,
        "stock.add",
        "Dodaj obrys materiału",
        "Rysuje ostatnio znalezione arkusze z wyciętymi miejscami na warstwie pomocniczej, której laser nie wypala.",
        Design,
        true,
        &["REQ-12-024", "REQ-12-026"],
        add_outline,
    );
    add::<ReferenceParams, ReferenceResult>(r, "stock.reference", "Zapamiętaj położenie arkusza", "Zapamiętuje, jak projekt leży teraz na największym znalezionym arkuszu. stock.follow przesunie potem zadanie za arkuszem.", Design, false, &["REQ-12-024"], reference);
    add::<FollowParams, FollowResult>(r, "stock.follow", "Dopasuj do materiału", "Szuka arkusza na obrazie stołu i ustawia korektę zadania: za zapamiętanym arkuszem (reference) albo do lewego dolnego rogu prostokątnego arkusza (corner). Projekt się nie zmienia.", Design, false, &["REQ-12-024"], follow);
    add::<NoParams, CheckResult>(
        r,
        "stock.check",
        "Sprawdź, czy projekt mieści się na materiale",
        "Podaje obiekty, które wychodzą poza ostatnio znaleziony arkusz albo wchodzą w wycięte miejsca.",
        Read,
        false,
        &["REQ-12-026"],
        check,
    );
}
