//! Kontury wypalanego pola w mm: inwersja, cicha strefa i kompensacja.

use bc_geom::ops::{self, BoolOp, Join};
use bc_geom::{BezPath, Point};

use crate::{maxicode, CodeError, CodeSpec, Laid, Matrix, Symbol};

/// Pas tła nad i pod paskami odwróconego kodu 1D, moduły.
const BAR_MARGIN: f64 = 2.0;

struct Pen {
    path: BezPath,
    /// Cofnięcie krawędzi do środka wypalanego pola.
    inset: f64,
}

impl Pen {
    /// Prostokąt wypalany albo (`hole`) zostawiany.
    fn rect(&mut self, [x0, y0, x1, y1]: [f64; 4], hole: bool) {
        let c = if hole { -self.inset } else { self.inset };
        let (x0, y0, x1, y1) = (x0 + c, y0 + c, x1 - c, y1 - c);
        let mut p = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        if hole {
            p.reverse();
        }
        self.ring(p.map(|(x, y)| Point::new(x, y)).into_iter());
    }

    fn ring(&mut self, points: impl Iterator<Item = Point>) {
        for (i, p) in points.enumerate() {
            if i == 0 {
                self.path.move_to(p);
            } else {
                self.path.line_to(p);
            }
        }
        self.path.close_path();
    }
}

/// Narożnik konturu: punkt siatki i suma normalnych do wnętrza pola (y w górę).
struct Corner {
    at: (usize, usize),
    inward: (f64, f64),
}

/// Kontury pól `on` z polem po lewej stronie; wiersz 0 na górze. Pola stykające się tylko
/// rogiem mają osobne kontury.
fn rings(w: usize, h: usize, on: &dyn Fn(usize, usize) -> bool) -> Vec<Vec<Corner>> {
    // kierunki: 0 w prawo, 1 w górę, 2 w lewo, 3 w dół; numer wiersza rośnie w dół
    const STEP: [(isize, isize); 4] = [(1, 0), (0, -1), (-1, 0), (0, 1)];
    // pole na lewo od krawędzi wychodzącej z narożnika; prawe to lewe poprzedniego kierunku
    const LEFT: [(isize, isize); 4] = [(0, -1), (-1, -1), (-1, 0), (0, 0)];
    const NORMAL: [(f64, f64); 4] = [(0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)];
    let filled = |x: isize, y: isize| {
        x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && on(x as usize, y as usize)
    };
    let edge = |(x, y): (isize, isize), dir: usize| {
        let (l, r) = (LEFT[dir], LEFT[(dir + 3) % 4]);
        filled(x + l.0, y + l.1) && !filled(x + r.0, y + r.1)
    };
    let mut seen = vec![false; (w + 1) * (h + 1)];
    let mut out = Vec::new();
    // każdy kontur ma krawędź w prawo, czyli dolny brzeg jakiegoś pola albo górny brzeg otworu
    for start in 0..seen.len() {
        let first = ((start % (w + 1)) as isize, (start / (w + 1)) as isize);
        if seen[start] || !edge(first, 0) {
            continue;
        }
        let (mut at, mut dir) = (first, 0);
        let mut ring = Vec::new();
        loop {
            if dir == 0 {
                seen[at.1 as usize * (w + 1) + at.0 as usize] = true;
            }
            at = (at.0 + STEP[dir].0, at.1 + STEP[dir].1);
            // najpierw w lewo: zostajemy przy tym samym polu
            let next = [dir + 1, dir, dir + 3]
                .map(|d| d % 4)
                .into_iter()
                .find(|d| edge(at, *d))
                .expect("kontur się zamyka");
            if next != dir {
                let (a, b) = (NORMAL[dir], NORMAL[next]);
                ring.push(Corner {
                    at: (at.0 as usize, at.1 as usize),
                    inward: (a.0 + b.0, a.1 + b.1),
                });
            }
            dir = next;
            if at == first && dir == 0 {
                break;
            }
        }
        out.push(ring);
    }
    out
}

/// Położenia linii siatki w mm: strefa, `n` modułów, strefa.
fn grid(before: f64, n: usize, step: f64, after: f64) -> Vec<f64> {
    let mut v = vec![0.0];
    v.extend((0..=n).map(|i| before + i as f64 * step));
    v.push(before + n as f64 * step + after);
    v
}

pub fn lay(
    spec: &CodeSpec,
    symbol: Symbol,
    [left, right, top]: [u32; 3],
    text: String,
) -> Result<Laid, CodeError> {
    let m = spec.module;
    let [left, right, top] = [left, right, top].map(f64::from);
    let mut pen = Pen {
        path: BezPath::new(),
        inset: spec.compensation,
    };
    let (size, modules);
    match symbol {
        Symbol::Bars(bars) => {
            let width: f64 = bars.iter().sum();
            let margin = if spec.invert { BAR_MARGIN * m } else { 0.0 };
            size = [(left + width + right) * m, spec.height + 2.0 * margin];
            modules = [width.round() as u32, 1];
            if spec.invert {
                pen.rect([0.0, 0.0, size[0], size[1]], false);
            }
            let mut x = left;
            for (i, w) in bars.iter().enumerate() {
                if i % 2 == 0 {
                    let side = [x * m, margin, (x + w) * m, margin + spec.height];
                    pen.rect(side, spec.invert);
                }
                x += w;
            }
        }
        Symbol::Cells(c, tall) => {
            // siatka z dodatkowym rzędem na cichą strefę z każdej strony
            let xs = grid(left * m, c.width, m, right * m);
            let ys = grid(top * m, c.height, tall * m, top * m);
            size = [xs[xs.len() - 1], ys[ys.len() - 1]];
            modules = [c.width as u32, c.height as u32];
            let (w, h) = (c.width + 2, c.height + 2);
            let on = |x: usize, y: usize| {
                // strefa zerowej szerokości nie może mieć krawędzi
                let real = xs[x + 1] > xs[x] && ys[y + 1] > ys[y];
                let inside = (1..=c.width).contains(&x) && (1..=c.height).contains(&y);
                real && (inside && c.get(x - 1, y - 1)) != spec.invert
            };
            for ring in rings(w, h, &on) {
                let c = pen.inset;
                pen.ring(ring.into_iter().map(|k| {
                    Point::new(
                        xs[k.at.0] + k.inward.0 * c,
                        size[1] - ys[k.at.1] + k.inward.1 * c,
                    )
                }));
            }
        }
        Symbol::Hexagons(c) => {
            let [w, h] = maxicode::SIZE;
            size = [(w + left + right) * m, (h + 2.0 * top) * m];
            modules = [c.width as u32, c.height as u32];
            pen.path = hexagons(spec, &c, [left, top], size)?;
        }
    }
    Ok(Laid {
        path: pen.path,
        size,
        modules,
        text,
    })
}

/// MaxiCode: sześciokąty i pierścienie celownika.
fn hexagons(
    spec: &CodeSpec,
    c: &Matrix,
    [left, top]: [f64; 2],
    size: [f64; 2],
) -> Result<BezPath, CodeError> {
    let m = spec.module;
    let fail = |e: ops::GeomError| CodeError::Param(e.to_string());
    let at = |(x, y): (f64, f64)| Point::new((x + left) * m, size[1] - (y + top) * m);
    let mut shapes = Vec::new();
    for y in 0..c.height {
        for x in 0..c.width {
            if c.get(x, y) {
                shapes.push(bc_geom::polyline_path(
                    &maxicode::hexagon(x, y).map(at),
                    true,
                ));
            }
        }
    }
    let o = at(maxicode::CENTER);
    let disc = |r: f64| bc_geom::ellipse_path(o.x, o.y, r * m, r * m);
    for [inner, outer] in maxicode::RINGS {
        shapes.extend(
            ops::boolean(&[disc(outer)], &[disc(inner)], BoolOp::Difference).map_err(fail)?,
        );
    }
    // sąsiednie sześciokąty łączą się w jedno pole
    let mut burned = ops::boolean(&shapes, &[], BoolOp::Union).map_err(fail)?;
    if spec.invert {
        let ground = [bc_geom::rect_path(0.0, 0.0, size[0], size[1], 0.0)];
        burned = ops::boolean(&ground, &burned, BoolOp::Difference).map_err(fail)?;
    }
    if spec.compensation > 0.0 {
        burned = ops::offset(&burned, -spec.compensation, Join::Miter).map_err(fail)?;
    }
    let mut out = BezPath::new();
    for p in &burned {
        out.extend(p.elements().iter().copied());
    }
    Ok(out)
}
