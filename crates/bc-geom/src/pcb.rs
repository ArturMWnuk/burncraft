//! Negatyw warstwy miedzi do wypalania farby na laminacie (ADR 0015).
//!
//! Wynik to obszar, po którym może iść **środek** wiązki: płytka minus miedź
//! powiększona o promień wiązki. Dzięki temu krawędź wypalenia wypada na krawędzi
//! miedzi, a ścieżki nie robią się węższe.

use std::collections::{BTreeMap, HashMap};

use crate::ops::{boolean, offset, signed_area_polys, BoolOp, GeomError, Join};
use crate::{bbox, ellipse_path, polyline_path, BezPath, Point, Rect};

/// O tyle mniejszy jest promień w rachunku (1 µm): odstęp równy szerokości wiązki
/// jeszcze przepuszcza tor.
const SLACK: f64 = 0.001;
/// Odstępy większe niż ta wartość nie są podawane w `min_gap`, mm.
const GAP_SEARCH: f64 = 1.0;
/// Największy bok płytki, mm.
const MAX_BOARD: f64 = 5000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskOptions {
    /// Szerokość wypalanej linii (średnica wiązki), mm.
    pub beam: f64,
    /// Dodatkowy zapas farby wokół miedzi, mm (np. na podtrawianie).
    pub clearance: f64,
    /// Szerokość pasa farby usuwanego wokół miedzi, mm; `None` = całe tło.
    pub band: Option<f64>,
}

/// Miejsce, w którym odstęp między dwoma obszarami miedzi jest węższy od wiązki.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TightGap {
    /// Środek najwęższego miejsca.
    pub at: Point,
    /// Odstęp, mm.
    pub gap: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EtchMask {
    /// Obszar toru środka wiązki (kształty zamknięte z otworami).
    pub region: Vec<BezPath>,
    /// Pary obszarów miedzi, między którymi farba zostanie (możliwe zwarcia).
    pub gaps: Vec<TightGap>,
    /// Najmniejszy odstęp między obszarami miedzi, gdy jest poniżej 1 mm.
    pub min_gap: Option<f64>,
    /// Pole farby do usunięcia: płytka bez miedzi i zapasu (w pasie, gdy podano `band`), mm².
    pub burn_area: f64,
    /// Pole miedzi i pole płytki, mm².
    pub copper_area: f64,
    pub board_area: f64,
    /// Pole miedzi poza obrysem płytki, mm².
    pub outside_area: f64,
}

/// Liczy obszar wypalania. `marks` to punkty prowadzące wiertło: kształty, w których
/// farba ma zniknąć także na miedzi (docelowe otwory w farbie, nie tor wiązki).
pub fn etch_mask(
    copper: &[BezPath],
    board: &[BezPath],
    marks: &[BezPath],
    opt: &MaskOptions,
) -> Result<EtchMask, GeomError> {
    let bad = |m: &str| Err(GeomError::Invalid(m.into()));
    if !(opt.beam.is_finite() && opt.beam > 0.0) {
        return bad("szerokość wiązki musi być > 0");
    }
    if !(opt.clearance.is_finite() && opt.clearance >= 0.0) {
        return bad("zapas farby musi być ≥ 0");
    }
    if let Some(b) = opt.band {
        if !(b.is_finite() && b > opt.beam + opt.clearance) {
            return bad("pas wokół ścieżek musi być szerszy od wiązki i zapasu farby");
        }
    }
    let islands = boolean(copper, &[], BoolOp::Union)?;
    let Some(cu_box) = bounds(&islands) else {
        return bad("warstwa miedzi jest pusta");
    };
    let board = boolean(board, &[], BoolOp::Union)?;
    let Some(all) = bounds(&board).map(|b| b.union(cu_box)) else {
        return bad("obrys płytki jest pusty");
    };
    if all.width().max(all.height()) > MAX_BOARD {
        return bad("płytka jest większa niż 5 m");
    }
    let r = (opt.beam / 2.0 + opt.clearance - SLACK).max(0.0);
    let grown = offset(&islands, r, Join::Round)?;
    let mut region = boolean(&board, &grown, BoolOp::Difference)?;
    let mut paint = if opt.clearance > 0.0 {
        let kept = offset(&islands, opt.clearance, Join::Round)?;
        boolean(&board, &kept, BoolOp::Difference)?
    } else {
        boolean(&board, &islands, BoolOp::Difference)?
    };
    if let Some(band) = opt.band {
        let outer = offset(&islands, band - opt.beam / 2.0, Join::Round)?;
        region = boolean(&region, &outer, BoolOp::Intersection)?;
        let strip = offset(&islands, band, Join::Round)?;
        paint = boolean(&paint, &strip, BoolOp::Intersection)?;
    }
    if !marks.is_empty() {
        let mut dots = Vec::new();
        for m in marks {
            let inner = offset(std::slice::from_ref(m), -opt.beam / 2.0, Join::Round)?;
            if inner.is_empty() {
                // punkt nie większy od wiązki: jedna kropka w środku
                if let Some(c) = bbox(m).map(|b| b.center()) {
                    dots.push(ellipse_path(c.x, c.y, 0.02, 0.02));
                }
            }
            dots.extend(inner);
        }
        region = boolean(&region, &dots, BoolOp::Union)?;
    }
    let near = pair_gaps(&islands, 2.0 * r);
    let gaps: Vec<TightGap> = near.into_iter().filter(|g| g.gap < 2.0 * r).collect();
    // najmniejszy odstęp: coraz szersze szukanie, aż coś się znajdzie
    let mut min_gap = smallest(&gaps);
    let mut reach = (4.0 * r).max(0.1);
    while min_gap.is_none() && reach < 2.0 * GAP_SEARCH {
        let d = reach.min(GAP_SEARCH);
        min_gap = smallest(&pair_gaps(&islands, d)).filter(|g| *g <= d);
        reach *= 2.0;
    }
    let area = |v: &[BezPath]| v.iter().map(signed_area_polys).sum::<f64>();
    Ok(EtchMask {
        burn_area: area(&paint),
        copper_area: area(&islands),
        board_area: area(&board),
        outside_area: area(&boolean(&islands, &board, BoolOp::Difference)?),
        region,
        gaps,
        min_gap,
    })
}

fn bounds(paths: &[BezPath]) -> Option<Rect> {
    paths.iter().filter_map(bbox).reduce(|a, b| a.union(b))
}

fn smallest(g: &[TightGap]) -> Option<f64> {
    g.iter().map(|g| g.gap).min_by(f64::total_cmp)
}

/// Najwęższe miejsce każdej pary obszarów leżących bliżej niż `reach`.
fn pair_gaps(islands: &[BezPath], reach: f64) -> Vec<TightGap> {
    if reach <= 0.0 {
        return Vec::new();
    }
    let cell = reach.max(0.25);
    let key = |p: Point| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    // odcinki pocięte na kawałki nie dłuższe od oczka siatki
    let mut segs: Vec<(usize, Point, Point)> = Vec::new();
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (n, p) in islands.iter().enumerate() {
        for ring in crate::flatten(p, 0.001) {
            for w in ring.windows(2) {
                let k = ((w[1] - w[0]).hypot() / cell).ceil().max(1.0) as usize;
                for i in 0..k {
                    let at = |i: usize| w[0].lerp(w[1], i as f64 / k as f64);
                    let (a, b) = (at(i), at(i + 1));
                    grid.entry(key(a.midpoint(b))).or_default().push(segs.len());
                    segs.push((n, a, b));
                }
            }
        }
    }
    let mut best: BTreeMap<(usize, usize), TightGap> = BTreeMap::new();
    for (n, a, b) in &segs {
        let (cx, cy) = key(a.midpoint(*b));
        // środki kawałków dzieli najwyżej reach + cell ≤ 2 oczka
        for (dx, dy) in (-2..=2).flat_map(|x| (-2..=2).map(move |y| (x, y))) {
            for k in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                let (m, c, d) = segs[*k];
                if m <= *n {
                    continue;
                }
                let (gap, at) = segment_gap(*a, *b, c, d);
                if gap < reach && best.get(&(*n, m)).is_none_or(|g| gap < g.gap) {
                    best.insert((*n, m), TightGap { at, gap });
                }
            }
        }
    }
    best.into_values().collect()
}

/// Odległość rozłącznych odcinków i środek najkrótszego połączenia.
fn segment_gap(a: Point, b: Point, c: Point, d: Point) -> (f64, Point) {
    let foot = |p: Point, a: Point, b: Point| {
        let ab = b - a;
        let l = ab.hypot2();
        let t = if l > 0.0 {
            ((p - a).dot(ab) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = a + ab * t;
        ((p - q).hypot(), p.midpoint(q))
    };
    [foot(a, c, d), foot(b, c, d), foot(c, a, b), foot(d, a, b)]
        .into_iter()
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .expect("cztery kandydatury")
}

/// Płytka z linii obrysu narysowanych pisakiem o szerokości `pen` (kształty `strokes`):
/// wnętrze zamkniętych konturów, z wycięciami wewnątrz płytki.
pub fn board_from_strokes(strokes: &[BezPath], pen: f64) -> Result<Vec<BezPath>, GeomError> {
    let open = || GeomError::Invalid("obrys płytki nie jest zamknięty".into());
    // zamknięty kontur z linii to obszar z otworem; linia otwarta otworu nie ma
    let (mut closed, mut loose) = (Vec::new(), Vec::new());
    for p in boolean(strokes, &[], BoolOp::Union)? {
        let rings = crate::flatten(&p, 0.001);
        if rings.len() > 1 {
            closed.push(polyline_path(&rings[0], true));
        } else {
            loose.push(p);
        }
    }
    let inner = bounds(&closed).ok_or_else(open)?;
    let wraps = |b: Rect| b.x0 < inner.x0 && b.y0 < inner.y0 && b.x1 > inner.x1 && b.y1 > inner.y1;
    // sam otwór montażowy w otwartym obrysie nie jest płytką
    if bounds(&loose).is_some_and(wraps) {
        return Err(open());
    }
    // zagnieżdżone kontury: płytka, wycięcie, płytka w wycięciu… (even-odd)
    let mut nested = BezPath::new();
    for c in offset_each(&closed, -pen / 2.0)? {
        nested.extend(c);
    }
    let out = boolean(&[nested], &[], BoolOp::Union)?;
    if out.is_empty() {
        return Err(open());
    }
    Ok(out)
}

fn offset_each(paths: &[BezPath], delta: f64) -> Result<Vec<BezPath>, GeomError> {
    let mut out = Vec::new();
    for p in paths {
        out.extend(offset(std::slice::from_ref(p), delta, Join::Miter)?);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "pcb_tests.rs"]
mod tests;
