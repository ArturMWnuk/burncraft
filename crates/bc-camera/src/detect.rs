//! Wykrywanie wzorców kalibracji i znaczników AprilTag / ArUco (ADR 0022 §3–4).
//!
//! Współrzędne wyników: piksele, środek lewego górnego piksela to 0,5; 0,5.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::Gray;
use crate::lens::View;
use crate::math::{apply, homography, P2};
use crate::CameraError;

/// Rodzina znaczników we wzorcach drukowanych przez program.
pub const FAMILY: &str = "36h11";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PatternKind {
    /// Szachownica; cols × rows to liczba pól.
    Chessboard,
    /// Siatka kropek; cols × rows to liczba kropek.
    Dots,
    /// Siatka znaczników AprilTag 36h11 o numerach od 0, wierszami od lewego górnego rogu.
    Apriltag,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    pub kind: PatternKind,
    pub cols: u32,
    pub rows: u32,
    /// Odstęp między sąsiednimi polami, kropkami albo znacznikami, mm.
    pub step: f64,
}

impl Pattern {
    pub fn validate(&self) -> Result<(), CameraError> {
        let (lo, hi) = match self.kind {
            PatternKind::Chessboard => (4, 40),
            PatternKind::Dots => (3, 40),
            PatternKind::Apriltag => (2, 20),
        };
        if !(lo..=hi).contains(&self.cols) || !(lo..=hi).contains(&self.rows) {
            return Err(CameraError::Invalid(format!("cols, rows: {lo}–{hi}")));
        }
        if !(1.0..=200.0).contains(&self.step) {
            return Err(CameraError::Invalid("step: 1–200 mm".into()));
        }
        Ok(())
    }

    /// Rogi znacznika `id` na wzorcu (mm, y w dół): od lewego górnego zgodnie z zegarem.
    fn tag_corners(&self, id: usize) -> Option<[P2; 4]> {
        let (cols, rows) = (self.cols as usize, self.rows as usize);
        if id >= cols * rows {
            return None;
        }
        // 8 modułów znacznika i po jednym module odstępu z każdej strony
        let m = self.step / 10.0;
        let (x, y) = (
            (id % cols) as f64 * self.step + m,
            (id / cols) as f64 * self.step + m,
        );
        let s = 8.0 * m;
        Some([[x, y], [x + s, y], [x + s, y + s], [x, y + s]])
    }
}

/// Znajduje wzorzec na zdjęciu: pary (mm na wzorcu, piksele).
pub fn find_pattern(img: &Gray, p: &Pattern) -> Result<View, CameraError> {
    p.validate()?;
    let grid = |points: Vec<P2>, cols: usize, rows: usize, what: &str| {
        let found = points.len();
        grid(&points, cols, rows)
            .map(|g| {
                g.into_iter()
                    .map(|((i, j), q)| ([i as f64 * p.step, j as f64 * p.step], q))
                    .collect::<View>()
            })
            .ok_or_else(|| {
                CameraError::NotFound(format!(
                    "nie widać całego wzorca {} × {}: potrzeba {} {what}, znaleziono {found} — cały wzorzec musi być w kadrze, ostry i bez odblasków",
                    p.cols, p.rows, cols * rows
                ))
            })
    };
    match p.kind {
        PatternKind::Chessboard => {
            let (c, r) = (p.cols as usize - 1, p.rows as usize - 1);
            let mut g = grid(chess_corners(img), c, r, "narożników pól")?;
            refine_corners(img, &mut g, c);
            Ok(g)
        }
        PatternKind::Dots => grid(dots(img), p.cols as usize, p.rows as usize, "kropek"),
        PatternKind::Apriltag => {
            let mut v = View::new();
            let mut count = 0;
            for t in tags(img, &[FAMILY]) {
                if let Some(c) = p.tag_corners(t.id) {
                    v.extend(c.into_iter().zip(t.corners));
                    count += 1;
                }
            }
            if count < 3 {
                return Err(CameraError::NotFound(format!(
                    "potrzeba co najmniej 3 znaczników wzorca, rozpoznano {count}"
                )));
            }
            Ok(v)
        }
    }
}

// ---------- progowanie i plamy ----------

/// Suma obszaru: (w + 1) × (h + 1).
fn integral(img: &Gray) -> Vec<u32> {
    let w = img.w + 1;
    let mut s = vec![0u32; w * (img.h + 1)];
    for y in 0..img.h {
        let mut row = 0u32;
        for x in 0..img.w {
            row = row.wrapping_add(u32::from(img.px[y * img.w + x]));
            s[(y + 1) * w + x + 1] = s[y * w + x + 1].wrapping_add(row);
        }
    }
    s
}

/// Ciemne piksele względem średniej okolicy.
pub(crate) fn dark_mask(img: &Gray, radius: usize) -> Vec<bool> {
    let s = integral(img);
    let w = img.w + 1;
    let mut out = vec![false; img.w * img.h];
    for y in 0..img.h {
        let (y0, y1) = (y.saturating_sub(radius), (y + radius + 1).min(img.h));
        for x in 0..img.w {
            let (x0, x1) = (x.saturating_sub(radius), (x + radius + 1).min(img.w));
            let sum = s[y1 * w + x1]
                .wrapping_sub(s[y0 * w + x1])
                .wrapping_sub(s[y1 * w + x0])
                .wrapping_add(s[y0 * w + x0]);
            let n = ((x1 - x0) * (y1 - y0)) as u64;
            out[y * img.w + x] = (u64::from(img.px[y * img.w + x]) + 8) * n < u64::from(sum);
        }
    }
    out
}

/// Spójne plamy (8 sąsiadów): listy indeksów pikseli.
pub(crate) fn blobs(mask: &mut [bool], w: usize, h: usize, min: usize) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] {
            continue;
        }
        mask[start] = false;
        let mut b = vec![start as u32];
        let mut at = 0;
        while at < b.len() {
            let i = b[at] as usize;
            at += 1;
            let (x, y) = (i % w, i / w);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let n = ny * w + nx;
                    if mask[n] {
                        mask[n] = false;
                        b.push(n as u32);
                    }
                }
            }
        }
        if b.len() >= min {
            out.push(b);
        }
    }
    out
}

pub(crate) fn bounds(b: &[u32], w: usize) -> [usize; 4] {
    b.iter().fold([usize::MAX, usize::MAX, 0, 0], |r, i| {
        let (x, y) = (*i as usize % w, *i as usize / w);
        [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)]
    })
}

pub(crate) fn window(img: &Gray) -> usize {
    (img.w.max(img.h) / 40).max(8)
}

fn dots(img: &Gray) -> Vec<P2> {
    round_blobs(img).into_iter().map(|d| d.0).collect()
}

/// Ciemne, okrągłe plamy: środek, średnica i odległość najdalszego piksela od środka.
pub(crate) fn round_blobs(img: &Gray) -> Vec<(P2, f64, f64)> {
    let mut mask = dark_mask(img, window(img));
    let mut out = Vec::new();
    for b in blobs(&mut mask, img.w, img.h, 12) {
        let [x0, y0, x1, y1] = bounds(&b, img.w);
        if x0 < 2 || y0 < 2 || x1 + 3 > img.w || y1 + 3 > img.h {
            continue;
        }
        let n = b.len() as f64;
        let (mut sx, mut sy, mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for i in &b {
            let (x, y) = ((*i as usize % img.w) as f64, (*i as usize / img.w) as f64);
            sx += x;
            sy += y;
            xx += x * x;
            yy += y * y;
            xy += x * y;
        }
        let (mx, my) = (sx / n, sy / n);
        let (a, d, c) = (xx / n - mx * mx, yy / n - my * my, xy / n - mx * my);
        // elipsa: pole = 4π√det(kowariancji)
        let ellipse = 4.0 * std::f64::consts::PI * (a * d - c * c).max(0.0).sqrt();
        if ellipse <= 0.0 || !(0.8..1.25).contains(&(n / ellipse)) {
            continue;
        }
        // środek ważony ciemnością: dokładniejszy niż jeden piksel
        let at = |x: usize, y: usize| f64::from(img.px[y * img.w + x]);
        let (mut lo, mut hi) = (255.0f64, 0.0f64);
        for y in y0 - 2..=y1 + 2 {
            for x in x0 - 2..=x1 + 2 {
                lo = lo.min(at(x, y));
                hi = hi.max(at(x, y));
            }
        }
        let cut = lo + (hi - lo) * 0.8;
        let (mut wx, mut wy, mut ws) = (0.0, 0.0, 0.0);
        for y in y0 - 2..=y1 + 2 {
            for x in x0 - 2..=x1 + 2 {
                let k = (cut - at(x, y)).max(0.0);
                wx += k * x as f64;
                wy += k * y as f64;
                ws += k;
            }
        }
        if ws > 0.0 {
            let size = 2.0 * (n / std::f64::consts::PI).sqrt();
            let far = b.iter().fold(0.0f64, |m, i| {
                let (x, y) = ((*i as usize % img.w) as f64, (*i as usize / img.w) as f64);
                m.max((x - mx).hypot(y - my))
            });
            out.push(([wx / ws + 0.5, wy / ws + 0.5], size, far));
        }
    }
    out
}

// ---------- szachownica ----------

const RING: [(isize, isize); 16] = [
    (0, -5),
    (2, -5),
    (4, -4),
    (5, -2),
    (5, 0),
    (5, 2),
    (4, 4),
    (2, 5),
    (0, 5),
    (-2, 5),
    (-4, 4),
    (-5, 2),
    (-5, 0),
    (-5, -2),
    (-4, -4),
    (-2, -5),
];

fn reduced(img: &Gray, s: usize) -> Gray {
    if s <= 1 {
        return img.clone();
    }
    let (w, h) = (img.w / s, img.h / s);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let mut v = 0usize;
            for j in 0..s {
                for i in 0..s {
                    v += usize::from(img.px[(y * s + j) * img.w + x * s + i]);
                }
            }
            px.push((v / (s * s)) as u8);
        }
    }
    Gray { w, h, px }
}

/// Miejsca, w których cztery pola stykają się rogami. Odpowiedź na pierścieniu 16 próbek:
/// naprzeciwległe próbki są równe, a przesunięte o 90° różne.
fn chess_corners(img: &Gray) -> Vec<P2> {
    let scale = img.w.max(img.h).div_ceil(1600).max(1);
    let g = reduced(img, scale);
    let (w, h) = (g.w, g.h);
    if w < 16 || h < 16 {
        return Vec::new();
    }
    let at = |x: usize, y: usize| i32::from(g.px[y * w + x]);
    let mut resp = vec![0i32; w * h];
    let mut top = 0;
    for y in 6..h - 6 {
        for x in 6..w - 6 {
            let r: [i32; 16] = std::array::from_fn(|i| {
                at(
                    x.wrapping_add_signed(RING[i].0),
                    y.wrapping_add_signed(RING[i].1),
                )
            });
            let sum: i32 = (0..4)
                .map(|n| ((r[n] + r[n + 8]) - (r[n + 4] + r[n + 12])).abs())
                .sum();
            let diff: i32 = (0..8).map(|n| (r[n] - r[n + 8]).abs()).sum();
            let ring: i32 = r.iter().sum();
            let mid = at(x, y) + at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1);
            let v = sum - diff - (ring - mid * 16 / 5).abs();
            resp[y * w + x] = v;
            top = top.max(v);
        }
    }
    let mut out: Vec<(i32, P2)> = Vec::new();
    let min = (top / 5).max(60);
    for y in 6..h - 6 {
        for x in 6..w - 6 {
            let v = resp[y * w + x];
            if v < min {
                continue;
            }
            let peak = (y - 4..=y + 4).all(|j| {
                (x - 4..=x + 4).all(|i| {
                    let o = resp[j * w + i];
                    o < v || (o == v && (j, i) >= (y, x))
                })
            });
            if peak {
                // środek ciężkości odpowiedzi
                let (mut sx, mut sy, mut s) = (0.0, 0.0, 0.0);
                for j in y - 2..=y + 2 {
                    for i in x - 2..=x + 2 {
                        let k = f64::from(resp[j * w + i].max(0));
                        sx += k * i as f64;
                        sy += k * j as f64;
                        s += k;
                    }
                }
                let f = scale as f64;
                out.push((v, [(sx / s + 0.5) * f, (sy / s + 0.5) * f]));
            }
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.0));
    out.truncate(3000);
    out.into_iter().map(|p| p.1).collect()
}

/// Dokładne położenie narożnika: gradient w okolicy jest prostopadły do kierunku ku narożnikowi.
fn refine_corners(img: &Gray, view: &mut View, cols: usize) {
    let at = |x: usize, y: usize| f64::from(img.px[y * img.w + x]);
    let before: Vec<P2> = view.iter().map(|v| v.1).collect();
    let dist =
        |a: usize, b: usize| (before[a][0] - before[b][0]).hypot(before[a][1] - before[b][1]);
    let near: Vec<f64> = (0..before.len())
        .map(|i| {
            let mut d = f64::INFINITY;
            if i % cols > 0 {
                d = d.min(dist(i, i - 1));
            }
            if i % cols + 1 < cols {
                d = d.min(dist(i, i + 1));
            }
            if i >= cols {
                d = d.min(dist(i, i - cols));
            }
            if i + cols < before.len() {
                d = d.min(dist(i, i + cols));
            }
            d
        })
        .collect();
    for (i, (_, q)) in view.iter_mut().enumerate() {
        let r = (near[i] * 0.35).clamp(3.0, 14.0);
        let start = *q;
        let mut c = [q[0] - 0.5, q[1] - 0.5];
        for _ in 0..20 {
            let (mut a, mut b, mut d, mut u, mut v) = (0.0, 0.0, 0.0, 0.0, 0.0);
            let (x0, y0) = ((c[0] - r).ceil(), (c[1] - r).ceil());
            let (x1, y1) = ((c[0] + r).floor(), (c[1] + r).floor());
            if x0 < 1.0 || y0 < 1.0 || x1 + 2.0 > img.w as f64 || y1 + 2.0 > img.h as f64 {
                break;
            }
            for y in y0 as usize..=y1 as usize {
                for x in x0 as usize..=x1 as usize {
                    let (dx, dy) = (x as f64 - c[0], y as f64 - c[1]);
                    let k = (-(dx * dx + dy * dy) / (r * r) * 2.0).exp();
                    let gx = (at(x + 1, y) - at(x - 1, y)) / 2.0;
                    let gy = (at(x, y + 1) - at(x, y - 1)) / 2.0;
                    a += k * gx * gx;
                    b += k * gx * gy;
                    d += k * gy * gy;
                    u += k * (gx * gx * dx + gx * gy * dy);
                    v += k * (gx * gy * dx + gy * gy * dy);
                }
            }
            let det = a * d - b * b;
            if det <= 1e-6 * (a + d).powi(2) {
                break;
            }
            let (sx, sy) = ((d * u - b * v) / det, (a * v - b * u) / det);
            c = [c[0] + sx, c[1] + sy];
            if (c[0] + 0.5 - start[0]).hypot(c[1] + 0.5 - start[1]) > r {
                c = [start[0] - 0.5, start[1] - 0.5];
                break;
            }
            if sx.hypot(sy) < 1e-3 {
                break;
            }
        }
        *q = [c[0] + 0.5, c[1] + 0.5];
    }
}

// ---------- siatka ----------

type Cell = (i32, i32);

/// Układa punkty w siatkę cols × rows (wierszami); `None`, gdy nie ma dokładnie jednej pełnej.
fn grid(points: &[P2], cols: usize, rows: usize) -> Option<Vec<((usize, usize), P2)>> {
    if points.len() < cols * rows {
        return None;
    }
    let n = points.len() as f64;
    let c = points
        .iter()
        .fold([0.0, 0.0], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
    let far = |p: &P2| (p[0] - c[0]).hypot(p[1] - c[1]);
    let mut seeds: Vec<usize> = (0..points.len()).collect();
    seeds.sort_by(|a, b| far(&points[*a]).total_cmp(&far(&points[*b])));
    seeds
        .into_iter()
        .take(40)
        .find_map(|s| pick(&grow(points, s)?, points, cols, rows))
}

/// Rozrasta siatkę od punktu `seed`, przewidując położenie sąsiadów z poprzedniego kroku.
fn grow(points: &[P2], seed: usize) -> Option<HashMap<Cell, usize>> {
    let sub = |a: P2, b: P2| [a[0] - b[0], a[1] - b[1]];
    let len = |v: P2| v[0].hypot(v[1]);
    let o = points[seed];
    let mut near: Vec<P2> = points
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != seed)
        .map(|(_, p)| sub(*p, o))
        .collect();
    near.sort_by(|a, b| len(*a).total_cmp(&len(*b)));
    let a = *near.first()?;
    let b = *near.iter().take(12).find(|v| {
        let cos = (a[0] * v[0] + a[1] * v[1]) / (len(a) * len(**v));
        cos.abs() < 0.75
    })?;
    // stały kierunek obiegu: x × y > 0 przy y w dół
    let b = if a[0] * b[1] - a[1] * b[0] < 0.0 {
        [-b[0], -b[1]]
    } else {
        b
    };
    let mut cell: HashMap<Cell, usize> = HashMap::from([((0, 0), seed)]);
    let mut taken = vec![false; points.len()];
    taken[seed] = true;
    let mut queue = std::collections::VecDeque::from([((0, 0), a, b)]);
    while let Some(((i, j), a, b)) = queue.pop_front() {
        let p = points[cell[&(i, j)]];
        for (di, dj) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            let k = (i + di, j + dj);
            if cell.contains_key(&k) {
                continue;
            }
            let (fi, fj) = (f64::from(di), f64::from(dj));
            let v = [a[0] * fi + b[0] * fj, a[1] * fi + b[1] * fj];
            let want = [p[0] + v[0], p[1] + v[1]];
            let Some((q, d)) = (0..points.len())
                .filter(|q| !taken[*q])
                .map(|q| (q, len(sub(points[q], want))))
                .min_by(|x, y| x.1.total_cmp(&y.1))
            else {
                continue;
            };
            if d > len(v) * 0.3 {
                continue;
            }
            taken[q] = true;
            cell.insert(k, q);
            let s = sub(points[q], p);
            let (na, nb) = if di != 0 {
                ([s[0] * fi, s[1] * fi], b)
            } else {
                (a, [s[0] * fj, s[1] * fj])
            };
            queue.push_back((k, na, nb));
        }
    }
    Some(cell)
}

/// Jedyny pełny prostokąt cols × rows (albo obrócony) w siatce.
fn pick(
    cell: &HashMap<Cell, usize>,
    points: &[P2],
    cols: usize,
    rows: usize,
) -> Option<Vec<((usize, usize), P2)>> {
    if cell.len() < cols * rows {
        return None;
    }
    let (mut i0, mut i1, mut j0, mut j1) = (0, 0, 0, 0);
    for (i, j) in cell.keys() {
        (i0, i1) = (i0.min(*i), i1.max(*i));
        (j0, j1) = (j0.min(*j), j1.max(*j));
    }
    let mut hits = Vec::new();
    for turned in [false, true] {
        if turned && cols == rows {
            break;
        }
        let (w, h) = if turned { (rows, cols) } else { (cols, rows) };
        let (w, h) = (w as i32, h as i32);
        for i in i0..=i1 - w + 1 {
            for j in j0..=j1 - h + 1 {
                if (0..w).all(|x| (0..h).all(|y| cell.contains_key(&(i + x, j + y)))) {
                    hits.push((i, j, turned));
                }
            }
        }
    }
    let [(i, j, turned)] = hits[..] else {
        return None;
    };
    let mut out = Vec::with_capacity(cols * rows);
    for r in 0..rows as i32 {
        for c in 0..cols as i32 {
            // obrót o 90° bez odbicia
            let k = if turned {
                (i + rows as i32 - 1 - r, j + c)
            } else {
                (i + c, j + r)
            };
            out.push(((c as usize, r as usize), points[cell[&k]]));
        }
    }
    Some(out)
}

// ---------- znaczniki ----------

/// Rozpoznany znacznik.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Tag {
    pub family: String,
    pub id: usize,
    /// Rogi na obrazie: lewy górny, prawy górny, prawy dolny, lewy dolny (dla znacznika prosto).
    pub corners: [P2; 4],
    /// Liczba poprawionych bitów.
    pub errors: u32,
}

/// Znajduje znaczniki podanych rodzin, także wypalone w negatywie.
pub fn tags(img: &Gray, families: &[&str]) -> Vec<Tag> {
    let mut out: Vec<Tag> = Vec::new();
    let sets: Vec<(&str, usize, &[u64], u32)> = families
        .iter()
        .filter_map(|f| {
            let (bits, codes) = bc_codes::markers::family(f)?;
            Some((*f, bits, codes, correction(f, bits, codes)))
        })
        .collect();
    let negative = Gray {
        px: img.px.iter().map(|v| 255 - v).collect(),
        ..img.clone()
    };
    for g in [img, &negative] {
        let mut mask = dark_mask(g, window(g));
        for b in blobs(&mut mask, g.w, g.h, 80) {
            let Some(q) = quad(&b, g).and_then(|q| sharpen(g, q)) else {
                continue;
            };
            let Some(t) = decode(g, q, &sets) else {
                continue;
            };
            let same = out.iter().any(|o| {
                o.id == t.id
                    && o.family == t.family
                    && (o.corners[0][0] - t.corners[0][0]).hypot(o.corners[0][1] - t.corners[0][1])
                        < 5.0
            });
            if !same {
                out.push(t);
            }
        }
    }
    out.sort_by(|a, b| (&a.family, a.id).cmp(&(&b.family, b.id)));
    out
}

fn turn(code: u64, n: usize) -> u64 {
    let mut r = 0;
    for y in 0..n {
        for x in 0..n {
            // piksel (x, y) obróconego wzoru bierze się z (y, n − 1 − x)
            let bit = code >> (n * n - 1 - ((n - 1 - x) * n + y)) & 1;
            r = r << 1 | bit;
        }
    }
    r
}

/// Ile bitów wolno poprawić, żeby nie pomylić numerów (najwyżej 2).
fn correction(name: &str, bits: usize, codes: &'static [u64]) -> u32 {
    use std::sync::{Mutex, OnceLock};
    static KNOWN: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    if let Some(c) = known.lock().unwrap_or_else(|e| e.into_inner()).get(name) {
        return *c;
    }
    let mut min = 64;
    for (i, c) in codes.iter().enumerate() {
        let mut r = *c;
        for k in 0..4 {
            for o in &codes[i + usize::from(k == 0)..] {
                min = min.min((r ^ o).count_ones());
            }
            r = turn(r, bits);
        }
    }
    let c = (min.saturating_sub(1) / 2).min(2);
    known
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name.to_string(), c);
    c
}

/// Czworokąt opisany na plamie: przekątna i najdalsze punkty po obu jej stronach.
fn quad(b: &[u32], g: &Gray) -> Option<[P2; 4]> {
    let [x0, y0, x1, y1] = bounds(b, g.w);
    let (bw, bh) = (x1 - x0, y1 - y0);
    if bw < 10 || bh < 10 || x0 == 0 || y0 == 0 || x1 + 1 >= g.w || y1 + 1 >= g.h {
        return None;
    }
    // wystarczą skrajne piksele wierszy
    let mut rows = vec![(usize::MAX, 0usize); bh + 1];
    for i in b {
        let (x, y) = (*i as usize % g.w, *i as usize / g.w - y0);
        rows[y] = (rows[y].0.min(x), rows[y].1.max(x));
    }
    let edge: Vec<P2> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.0 <= r.1)
        .flat_map(|(y, r)| {
            let y = (y + y0) as f64;
            [[r.0 as f64, y], [r.1 as f64, y]]
        })
        .collect();
    let farthest = |from: P2| {
        edge.iter()
            .copied()
            .max_by(|a, b| {
                let d = |p: &P2| (p[0] - from[0]).hypot(p[1] - from[1]);
                d(a).total_cmp(&d(b))
            })
            .unwrap_or(from)
    };
    let mid = [(x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0];
    let a = farthest(mid);
    let c = farthest(a);
    let d = [c[0] - a[0], c[1] - a[1]];
    let l = d[0].hypot(d[1]);
    let side = |p: &P2| (d[0] * (p[1] - a[1]) - d[1] * (p[0] - a[0])) / l;
    let p = edge
        .iter()
        .copied()
        .max_by(|x, y| side(x).total_cmp(&side(y)))?;
    let q = edge
        .iter()
        .copied()
        .min_by(|x, y| side(x).total_cmp(&side(y)))?;
    if side(&p) < l * 0.15 || -side(&q) < l * 0.15 {
        return None;
    }
    // zgodnie z zegarem na ekranie (y w dół)
    let r = [a, q, c, p];
    // cała plama leży wewnątrz
    let slack = 2.0 + l * 0.03;
    for k in 0..4 {
        let (s, e) = (r[k], r[(k + 1) % 4]);
        let v = [e[0] - s[0], e[1] - s[1]];
        let n = v[0].hypot(v[1]);
        if n < 8.0
            || edge
                .iter()
                .any(|t| (v[0] * (t[1] - s[1]) - v[1] * (t[0] - s[0])) / n < -slack)
        {
            return None;
        }
    }
    Some(r)
}

fn sample(g: &Gray, x: f64, y: f64) -> Option<f64> {
    if !(x >= 0.0 && y >= 0.0 && x < (g.w - 1) as f64 && y < (g.h - 1) as f64) {
        return None;
    }
    let (i, j) = (x as usize, y as usize);
    let (fx, fy) = (x - i as f64, y - j as f64);
    let at = |i: usize, j: usize| f64::from(g.px[j * g.w + i]);
    Some(
        (at(i, j) * (1.0 - fx) + at(i + 1, j) * fx) * (1.0 - fy)
            + (at(i, j + 1) * (1.0 - fx) + at(i + 1, j + 1) * fx) * fy,
    )
}

/// Poprawia boki czworokąta po gradiencie i zwraca ich przecięcia.
fn sharpen(g: &Gray, q: [P2; 4]) -> Option<[P2; 4]> {
    // prosta: punkt i kierunek
    let mut lines = [([0.0; 2], [0.0; 2]); 4];
    for k in 0..4 {
        let (a, b) = (q[k], q[(k + 1) % 4]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = d[0].hypot(d[1]);
        let out = [d[1] / l, -d[0] / l];
        let reach = (l / 14.0).clamp(2.0, 10.0);
        let n = (l / 2.0).clamp(8.0, 80.0) as usize;
        let mut pts: Vec<P2> = Vec::with_capacity(n);
        for i in 0..n {
            let t = 0.08 + 0.84 * (i as f64 + 0.5) / n as f64;
            let p = [a[0] + d[0] * t, a[1] + d[1] * t];
            // przejście ciemny → jasny na zewnątrz
            let step = 0.5;
            let m = (reach / step) as i32;
            let v = |s: f64| sample(g, p[0] + out[0] * s, p[1] + out[1] * s);
            let grad = |s: f64| Some(v(s + 1.0)? - v(s - 1.0)?);
            let mut best: Option<(f64, f64)> = None;
            for s in -m..=m {
                let s = f64::from(s) * step;
                if let Some(e) = grad(s) {
                    if best.is_none_or(|b| e > b.1) {
                        best = Some((s, e));
                    }
                }
            }
            let Some((s, e)) = best.filter(|b| b.1 > 12.0) else {
                continue;
            };
            let shift = match (grad(s - step), grad(s + step)) {
                (Some(l), Some(r)) if 2.0 * e - l - r > 1e-6 => {
                    (0.5 * (r - l) / (2.0 * e - l - r)).clamp(-0.5, 0.5) * step
                }
                _ => 0.0,
            };
            let s = s + shift;
            pts.push([p[0] + out[0] * s, p[1] + out[1] * s]);
        }
        if pts.len() < 5 {
            return None;
        }
        let mut line = fit(&pts);
        let off =
            |l: &(P2, P2), p: &P2| (l.1[0] * (p[1] - l.0[1]) - l.1[1] * (p[0] - l.0[0])).abs();
        for _ in 0..2 {
            let mut e: Vec<f64> = pts.iter().map(|p| off(&line, p)).collect();
            e.sort_by(f64::total_cmp);
            let cut = (e[e.len() / 2] * 3.0).max(0.3);
            let good: Vec<P2> = pts
                .iter()
                .copied()
                .filter(|p| off(&line, p) <= cut)
                .collect();
            if good.len() < 5 {
                return None;
            }
            line = fit(&good);
        }
        lines[k] = line;
    }
    let mut r = [[0.0; 2]; 4];
    for k in 0..4 {
        let ((p, u), (s, v)) = (lines[(k + 3) % 4], lines[k]);
        let det = u[0] * v[1] - u[1] * v[0];
        if det.abs() < 0.1 {
            return None;
        }
        let t = ((s[0] - p[0]) * v[1] - (s[1] - p[1]) * v[0]) / det;
        r[k] = [p[0] + u[0] * t, p[1] + u[1] * t];
        if (r[k][0] - q[k][0]).hypot(r[k][1] - q[k][1]) > 12.0 {
            return None;
        }
    }
    Some(r)
}

/// Prosta najmniejszych kwadratów (odległości prostopadłe).
fn fit(p: &[P2]) -> (P2, P2) {
    let n = p.len() as f64;
    let m = p
        .iter()
        .fold([0.0, 0.0], |s, q| [s[0] + q[0] / n, s[1] + q[1] / n]);
    let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
    for q in p {
        let (x, y) = (q[0] - m[0], q[1] - m[1]);
        a += x * x;
        b += x * y;
        c += y * y;
    }
    let t = 0.5 * (2.0 * b).atan2(a - c);
    (m, [t.cos(), t.sin()])
}

fn decode(g: &Gray, q: [P2; 4], sets: &[(&str, usize, &[u64], u32)]) -> Option<Tag> {
    let unit = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let pairs: Vec<(P2, P2)> = unit.into_iter().zip(q).collect();
    let h = homography(&pairs)?;
    let mut best: Option<Tag> = None;
    for bits in 4..=8usize {
        if !sets.iter().any(|s| s.1 == bits) {
            continue;
        }
        let n = bits + 2;
        let cell = |x: i32, y: i32| -> Option<f64> {
            let mut s = 0.0;
            for (dx, dy) in [(0.5, 0.5), (0.3, 0.3), (0.7, 0.3), (0.3, 0.7), (0.7, 0.7)] {
                let p = apply(
                    &h,
                    [
                        (f64::from(x) + dx) / n as f64,
                        (f64::from(y) + dy) / n as f64,
                    ],
                )?;
                s += sample(g, p[0], p[1])?;
            }
            Some(s / 5.0)
        };
        let m = n as i32;
        let (mut inner, mut outer) = (Vec::new(), Vec::new());
        for i in 0..m {
            for (x, y) in [(i, 0), (i, m - 1), (0, i), (m - 1, i)] {
                inner.push(cell(x, y)?);
            }
            for (x, y) in [(i, -1), (i, m), (-1, i), (m, i)] {
                outer.extend(cell(x, y));
            }
        }
        if outer.len() < n {
            continue;
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let (lo, hi) = (mean(&inner), mean(&outer));
        let mid = (lo + hi) / 2.0;
        let light = outer.iter().filter(|v| **v > mid).count();
        if hi - lo < 20.0 || inner.iter().any(|v| *v > mid) || light * 10 < outer.len() * 8 {
            continue;
        }
        let mut code = 0u64;
        for y in 1..=bits as i32 {
            for x in 1..=bits as i32 {
                code = code << 1 | u64::from(cell(x, y)? > mid);
            }
        }
        // obrót wzoru o 90° w prawo odpowiada przesunięciu rogów o jeden
        for k in 0..4 {
            for (name, b, codes, allow) in sets {
                if *b != bits {
                    continue;
                }
                for (id, c) in codes.iter().enumerate() {
                    let e = (c ^ code).count_ones();
                    if e <= *allow && best.as_ref().is_none_or(|t| e < t.errors) {
                        best = Some(Tag {
                            family: name.to_string(),
                            id,
                            corners: std::array::from_fn(|i| {
                                let c = q[(i + 4 - k) % 4];
                                [c[0] + 0.5, c[1] + 0.5]
                            }),
                            errors: e,
                        });
                    }
                }
            }
            code = turn(code, bits);
        }
    }
    best
}
