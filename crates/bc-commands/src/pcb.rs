//! Płytka PCB: negatyw miedzi do wypalania farby (ADR 0015, REQ-11-039…042).
//!
//! Laminat jest pomalowany, a laser usuwa farbę tam, gdzie miedź ma zostać wytrawiona.
//! Moc i prędkość dobiera użytkownik próbą na odpadzie — polecenie ich nie ustala.

use std::path::Path;

use bc_doc::{Kind, LayerMode, Object, ObjectId, T2_INDEX};
use bc_geom::pcb::{etch_mask, MaskOptions};
use bc_geom::{bbox, ellipse_path, rect_path, Affine, BezPath, Point, Rect};
use bc_io::gerber::{self, Side};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::edit::invalid;
use crate::files::io_err;
use crate::{ok, parse, schema_of, CmdError, CommandSpec, Registry, SafetyTier, Session};

/// Najwyżej tyle miejsc trafia do wyniku (`gap_count` podaje wszystkie).
const MAX_GAPS: usize = 200;

#[derive(Deserialize, JsonSchema, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
enum SideParam {
    /// Z atrybutu pliku albo jego nazwy.
    #[default]
    Auto,
    Top,
    /// Warstwa dolna: rysunek odbity w poziomie (płytka leży miedzią do góry).
    Bottom,
}

fn d_beam() -> f64 {
    0.1
}
fn d_margin() -> f64 {
    2.0
}
fn d_mark() -> f64 {
    0.4
}
fn d_at() -> [f64; 2] {
    [10.0, 10.0]
}
fn yes() -> bool {
    true
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EtchParams {
    /// Plik Gerber warstwy miedzi.
    copper: String,
    /// Plik Gerber obrysu płytki (Edge.Cuts, GKO, GM1). Bez niego: prostokąt wokół miedzi z marginesem `margin`.
    #[serde(default)]
    outline: Option<String>,
    /// Pliki wierceń (Excellon albo Gerber): punkty prowadzące wiertło w środkach otworów.
    #[serde(default)]
    drills: Vec<String>,
    /// Strona: auto | top | bottom (dół jest odbijany lustrzanie).
    #[serde(default)]
    side: SideParam,
    /// Zmierzona szerokość wypalanej linii, mm.
    #[serde(default = "d_beam")]
    beam_width: f64,
    /// Dodatkowy zapas farby wokół miedzi, mm (np. na podtrawianie).
    #[serde(default)]
    copper_margin: f64,
    /// Odstęp linii wypełnienia, mm (domyślnie połowa szerokości wiązki).
    #[serde(default)]
    interval: Option<f64>,
    /// Margines płytki bez pliku obrysu, mm.
    #[serde(default = "d_margin")]
    margin: f64,
    /// Wypal tylko pas tej szerokości wokół miedzi, mm (domyślnie całe tło).
    #[serde(default)]
    band: Option<f64>,
    /// Średnica punktu prowadzącego wiertło, mm (0 = bez punktów); nie większa niż otwór.
    #[serde(default = "d_mark")]
    drill_mark: f64,
    /// Położenie lewego dolnego rogu płytki [x, y], mm.
    #[serde(default = "d_at")]
    at: [f64; 2],
    /// Pokaż miedź jako obiekty pomocnicze (nigdy nie są wypalane).
    #[serde(default = "yes")]
    keep_copper: bool,
    /// Zastąp poprzedni wynik tej samej strony.
    #[serde(default = "yes")]
    replace: bool,
}

#[derive(Serialize, JsonSchema)]
struct GapInfo {
    x: f64,
    y: f64,
    /// Odstęp, mm.
    gap: f64,
}

#[derive(Serialize, JsonSchema)]
struct PcbWarning {
    /// gap_too_small | interval_too_wide | copper_outside_board | outside_workspace |
    /// side_unknown | not_copper | file
    code: &'static str,
    message: String,
}

#[derive(Serialize, JsonSchema)]
struct EtchResult {
    /// Grupa z obszarem wypalania i (gdy keep_copper) grupa pomocnicza z miedzią.
    ids: Vec<ObjectId>,
    layer: u8,
    side: &'static str,
    mirrored: bool,
    /// Wymiary płytki, mm.
    width: f64,
    height: f64,
    /// Pole farby do usunięcia, miedzi i płytki, mm².
    burn_area: f64,
    copper_area: f64,
    board_area: f64,
    /// Najmniejszy odstęp między obszarami miedzi, mm (`null` = ponad 1 mm).
    min_gap: Option<f64>,
    /// Miejsca węższe od wiązki, w których farba zostanie (najwyżej 200).
    gaps: Vec<GapInfo>,
    gap_count: usize,
    holes: usize,
    /// Usunięte obiekty poprzedniego wyniku.
    replaced: usize,
    warnings: Vec<PcbWarning>,
}

fn load(path: &str) -> Result<Vec<u8>, CmdError> {
    std::fs::read(path).map_err(|e| CmdError::new("failed", format!("{path}: {e}")))
}

/// Błąd pliku z jego nazwą: użytkownik podaje kilka plików naraz.
fn in_file(path: &str, e: bc_io::IoError) -> CmdError {
    let e = io_err(e);
    CmdError::new("failed", format!("{path}: {}", e.message))
}

fn failed(e: bc_geom::ops::GeomError) -> CmdError {
    CmdError::new("failed", e.to_string())
}

fn bounds(p: &[BezPath]) -> Option<Rect> {
    p.iter().filter_map(bbox).reduce(|a, b| a.union(b))
}

fn moved(p: &[BezPath], t: Affine) -> Vec<BezPath> {
    p.iter().map(|q| t * q.clone()).collect()
}

fn range(name: &str, v: f64, min: f64, max: f64) -> Result<f64, CmdError> {
    if v.is_finite() && v >= min && v <= max {
        Ok(v)
    } else {
        Err(invalid(format!("{name}: {min}–{max} mm")))
    }
}

/// Otwory z pliku wierceń: środki i średnice (szczelina = oba końce).
fn drill_points(
    path: &str,
    warnings: &mut Vec<String>,
) -> Result<(usize, Vec<(Point, f64)>), CmdError> {
    let data = load(path)?;
    let mut note = |w: Vec<String>| {
        let name = Path::new(path).file_name().unwrap_or_default();
        warnings.extend(w.iter().map(|m| format!("{}: {m}", name.to_string_lossy())));
    };
    if gerber::sniff(&data) {
        let g = gerber::read(&data).map_err(|e| in_file(path, e))?;
        note(g.warnings);
        return Ok((g.flashes.len(), g.flashes));
    }
    let d = bc_io::excellon::read(&data).map_err(|e| in_file(path, e))?;
    note(d.warnings);
    let mut out = Vec::new();
    for h in &d.holes {
        out.push((h.from, h.diameter));
        if h.to != h.from {
            out.push((h.to, h.diameter));
        }
    }
    Ok((d.holes.len(), out))
}

/// Najbardziej zewnętrzne obiekty z tagiem.
fn tagged(list: &[Object], tag: &str, out: &mut Vec<ObjectId>) {
    for o in list {
        if o.tags.iter().any(|t| t == tag) {
            out.push(o.id);
        } else {
            tagged(o.children(), tag, out);
        }
    }
}

fn etch(s: &mut Session, p: Value) -> Result<Value, CmdError> {
    let p: EtchParams = parse(p)?;
    let beam = range("beam_width", p.beam_width, 0.005, 5.0)?;
    let clearance = range("copper_margin", p.copper_margin, 0.0, 10.0)?;
    let interval = range("interval", p.interval.unwrap_or(beam / 2.0), 0.002, 5.0)?;
    let margin = range("margin", p.margin, 0.0, 1000.0)?;
    let mark = range("drill_mark", p.drill_mark, 0.0, 10.0)?;
    for v in p.at {
        range("at", v, -10_000.0, 10_000.0)?;
    }
    if let Some(b) = p.band {
        range("band", b, 0.0, 1000.0)?;
        if b <= beam + clearance {
            return Err(invalid(format!(
                "band: pas musi być szerszy niż {} mm (wiązka i zapas farby)",
                beam + clearance
            )));
        }
    }

    // ---------- pliki ----------
    let mut warnings: Vec<PcbWarning> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let g = gerber::read(&load(&p.copper)?).map_err(|e| in_file(&p.copper, e))?;
    notes.extend(g.warnings.iter().cloned());
    let copper_box = bounds(&g.image).ok_or_else(|| {
        CmdError::new("failed", format!("{}: warstwa miedzi jest pusta", p.copper))
    })?;
    if let Some(f) = g.function.as_deref().filter(|f| !f.starts_with("Copper")) {
        warnings.push(PcbWarning {
            code: "not_copper",
            message: format!("plik nie jest warstwą miedzi (funkcja: {f})"),
        });
    }
    let side = match p.side {
        SideParam::Top => Side::Top,
        SideParam::Bottom => Side::Bottom,
        SideParam::Auto => gerber::side(g.function.as_deref(), Path::new(&p.copper))
            .unwrap_or_else(|| {
                warnings.push(PcbWarning {
                    code: "side_unknown",
                    message: "plik nie podaje strony płytki — przyjęto górę (bez odbicia)".into(),
                });
                Side::Top
            }),
    };
    let board = match p.outline.as_deref().filter(|o| !o.trim().is_empty()) {
        Some(o) => gerber::board_outline(&load(o)?).map_err(|e| in_file(o, e))?,
        None => {
            let b = copper_box.inflate(margin, margin);
            vec![rect_path(b.x0, b.y0, b.width(), b.height(), 0.0)]
        }
    };
    let (mut holes, mut points) = (0, Vec::new());
    for d in p.drills.iter().filter(|d| !d.trim().is_empty()) {
        let (n, v) = drill_points(d, &mut notes)?;
        holes += n;
        points.extend(v);
    }
    warnings.extend(notes.into_iter().map(|message| PcbWarning {
        code: "file",
        message,
    }));
    s.tick(1, 4)?;

    // ---------- położenie: lewy dolny róg płytki w `at`, dół odbity ----------
    let mirrored = side == Side::Bottom;
    let flip = Affine::scale_non_uniform(if mirrored { -1.0 } else { 1.0 }, 1.0);
    let b = bounds(&moved(&board, flip))
        .ok_or_else(|| CmdError::new("failed", "obrys płytki jest pusty"))?;
    let t = Affine::translate((p.at[0] - b.x0, p.at[1] - b.y0)) * flip;
    let (copper, board) = (moved(&g.image, t), moved(&board, t));
    let marks: Vec<BezPath> = points
        .iter()
        .filter(|(_, d)| mark > 0.0 && *d > 0.0)
        .map(|(c, d)| {
            let (c, r) = (t * *c, mark.min(*d) / 2.0);
            ellipse_path(c.x, c.y, r, r)
        })
        .collect();

    // ---------- obszar wypalania ----------
    let m = etch_mask(
        &copper,
        &board,
        &marks,
        &MaskOptions {
            beam,
            clearance,
            band: p.band,
        },
    )
    .map_err(failed)?;
    s.tick(2, 4)?;
    if m.region.is_empty() {
        return Err(CmdError::new(
            "failed",
            "nie ma czego wypalać: miedź z zapasem zajmuje całą płytkę",
        ));
    }
    s.tick(3, 4)?;
    if !m.gaps.is_empty() {
        warnings.push(PcbWarning {
            code: "gap_too_small",
            message: format!(
                "{} miejsc węższych od wiązki (najmniejszy odstęp {:.3} mm): farba tam zostanie i po trawieniu może być zwarcie",
                m.gaps.len(),
                m.min_gap.unwrap_or(0.0)
            ),
        });
    }
    if interval > beam {
        warnings.push(PcbWarning {
            code: "interval_too_wide",
            message: format!(
                "odstęp linii {interval} mm jest większy od wiązki {beam} mm: między liniami zostaną paski farby"
            ),
        });
    }
    if m.outside_area > 0.01 {
        warnings.push(PcbWarning {
            code: "copper_outside_board",
            message: format!("{:.2} mm² miedzi leży poza obrysem płytki", m.outside_area),
        });
    }
    let (w, h) = (b.width(), b.height());
    let ws = &s.doc.workspace;
    if p.at[0] < 0.0 || p.at[1] < 0.0 || p.at[0] + w > ws.width || p.at[1] + h > ws.height {
        warnings.push(PcbWarning {
            code: "outside_workspace",
            message: "płytka wystaje poza pole robocze".into(),
        });
    }

    // ---------- dokument ----------
    let name = if mirrored { "PCB Bottom" } else { "PCB Top" };
    let tag = if mirrored { "pcb:bottom" } else { "pcb:top" };
    let mut replaced = 0;
    if p.replace {
        let mut old = Vec::new();
        tagged(&s.doc.objects, tag, &mut old);
        replaced = old.len();
        for id in old {
            s.doc.remove(id)?;
        }
    }
    let (layer, new) = bc_io::named_layer(&mut s.doc, name).map_err(io_err)?;
    let l = s.doc.layer_mut(layer)?;
    if new {
        // wypełnienie z obrysem: czysta krawędź i odstępy węższe od kroku linii
        l.mode = LayerMode::FillLine;
    }
    l.params.interval = interval;
    let mut group = |name: String, layer: u8, helper: bool, kinds: Vec<Kind>| {
        let children = kinds
            .into_iter()
            .map(|k| {
                let mut o = Object::new(s.doc.alloc_id(), layer, k);
                o.helper = helper;
                o.tags = vec![tag.into()];
                o
            })
            .collect();
        let id = s.doc.alloc_id();
        let mut o = Object::new(id, layer, Kind::Group { children });
        o.name = Some(name);
        o.helper = helper;
        o.tags = vec![tag.into()];
        s.doc.objects.push(o);
        id
    };
    let paths =
        |v: &[BezPath]| -> Vec<Kind> { v.iter().map(|q| Kind::Path { d: path_data(q) }).collect() };
    let mut ids = vec![group(name.into(), layer, false, paths(&m.region))];
    let mut extra = if p.keep_copper {
        paths(&copper)
    } else {
        Vec::new()
    };
    // kółka wokół miejsc, w których farba zostanie
    extra.extend(m.gaps.iter().take(MAX_GAPS).map(|g| Kind::Ellipse {
        cx: g.at.x,
        cy: g.at.y,
        rx: 0.5,
        ry: 0.5,
    }));
    if !extra.is_empty() {
        ids.push(group(format!("{name} (Cu)"), T2_INDEX, true, extra));
    }
    crate::builtin::ensure_in_range(&s.doc, &ids)?;
    s.selection = vec![ids[0]];
    ok(EtchResult {
        ids,
        layer,
        side: if mirrored { "bottom" } else { "top" },
        mirrored,
        width: w,
        height: h,
        burn_area: m.burn_area,
        copper_area: m.copper_area,
        board_area: m.board_area,
        min_gap: m.min_gap,
        gap_count: m.gaps.len(),
        gaps: m
            .gaps
            .iter()
            .take(MAX_GAPS)
            .map(|g| GapInfo {
                x: g.at.x,
                y: g.at.y,
                gap: g.gap,
            })
            .collect(),
        holes,
        replaced,
        warnings,
    })
}

/// Dane ścieżki z dokładnością 0,1 µm (krótszy plik projektu).
fn path_data(p: &BezPath) -> String {
    let r = |q: Point| Point::new((q.x * 1e4).round() / 1e4, (q.y * 1e4).round() / 1e4);
    let mut out = BezPath::new();
    for ring in bc_geom::flatten(p, 0.001) {
        let pts: Vec<Point> = ring.into_iter().map(r).collect();
        let n = pts.len().saturating_sub(1);
        out.extend(bc_geom::polyline_path(&pts[..n], true));
    }
    out.to_svg()
}

pub(crate) fn register_all(r: &mut Registry) {
    r.register(
        CommandSpec {
            executor: crate::Executor::Document,
            id: "pcb.etch_mask",
            title: "Negatyw miedzi PCB",
            description: "Przygotowuje wypalanie farby na laminacie z plików Gerber: obszar płytki bez miedzi (farba zostaje na ścieżkach), z uwzględnieniem szerokości wiązki, odbiciem warstwy dolnej, opcjonalnym pasem wokół ścieżek i punktami prowadzącymi wiertło (Excellon). Tworzy warstwę „PCB Top” albo „PCB Bottom”; ponowne wywołanie zastępuje wynik i zachowuje moc oraz prędkość warstwy. Moc i prędkość trzeba dobrać próbą na odpadzie. Ostrzega o odstępach węższych od wiązki.",
            params_schema: schema_of::<EtchParams>(),
            result_schema: schema_of::<EtchResult>(),
            undoable: true,
            requires_device: false,
            safety_tier: SafetyTier::Design,
            shortcut: None,
            requirements: &[
                "REQ-02-082",
                "REQ-02-083",
                "REQ-11-039",
                "REQ-11-040",
                "REQ-11-041",
                "REQ-11-042",
            ],
        },
        etch,
    );
}
