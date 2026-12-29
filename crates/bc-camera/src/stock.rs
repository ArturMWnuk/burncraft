//! Arkusz materiału na obrazie stołu: obrys, obrót, wcześniej wycięte miejsca i śledzenie
//! przesunięcia (ADR 0023).

use std::collections::HashMap;

use bc_geom::register::{fit, parts, Model};
use bc_geom::{Affine, Point};
use schemars::JsonSchema;
use serde::Serialize;

use crate::align::{Bed, Rgba};
use crate::math::P2;
use crate::CameraError;

/// Dłuższy bok obrazu, na którym liczy się obrys.
const SIDE: usize = 1200;
/// Najmniejsza różnica jasności między stołem a materiałem.
const CONTRAST: f64 = 14.0;
/// Największy średni błąd dopasowania tego samego arkusza, mm.
const SAME: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Najmniejszy arkusz, mm².
    pub min_area: f64,
    /// Najmniejsze wycięte miejsce, mm².
    pub min_hole: f64,
    /// Wygładzenie faktury stołu i materiału, mm.
    pub smooth: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            min_area: 400.0,
            min_hole: 25.0,
            smooth: 1.0,
        }
    }
}

/// Prostokąt opisany na arkuszu.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Rect {
    /// Rogi od lewego dolnego, przeciwnie do ruchu wskazówek zegara, mm.
    pub corners: [P2; 4],
    /// Szerokość i wysokość, mm.
    pub size: [f64; 2],
    /// Obrót dolnego boku względem osi X, stopnie (−45, 45].
    pub angle: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Sheet {
    /// Obrys zewnętrzny w układzie stołu, mm.
    pub outline: Vec<P2>,
    /// Wcześniej wycięte miejsca, przez które widać stół.
    pub holes: Vec<Vec<P2>>,
    /// Pole materiału bez wyciętych miejsc, mm².
    pub area: f64,
    pub rect: Rect,
    /// Czy arkusz jest prostokątny (bez liczenia wyciętych miejsc w środku).
    pub rectangular: bool,
    /// Arkusz wychodzi poza obraz, więc obrys nie jest cały.
    pub clipped: bool,
}

/// Odległość barwy od stołu dla każdego punktu pomniejszonego obrazu; `seen` = kamera widzi.
struct Map {
    w: usize,
    h: usize,
    v: Vec<f32>,
    seen: Vec<bool>,
}

fn colors(img: &Rgba) -> &[[u8; 4]] {
    img.data.as_chunks::<4>().0
}

fn differ(a: &[u8; 4], b: &[u8; 4]) -> f32 {
    (0..3)
        .map(|i| a[i].abs_diff(b[i]))
        .max()
        .unwrap_or(0)
        .into()
}

/// Barwa stołu: mediana pasa przy brzegu widzianego obszaru.
fn bed_color(img: &Rgba) -> Option<[u8; 4]> {
    let (w, h) = (img.w as usize, img.h as usize);
    let px = colors(img);
    let band = (w.max(h) / 25).max(2);
    let mut hist = [[0u32; 256]; 3];
    let mut n = 0;
    let mut add = |c: &[u8; 4]| {
        for i in 0..3 {
            hist[i][usize::from(c[i])] += 1;
        }
        n += 1;
    };
    // pas od pierwszego widzianego piksela każdego wiersza i kolumny, z obu stron
    for y in 0..h {
        let row = &px[y * w..(y + 1) * w];
        row.iter()
            .filter(|c| c[3] > 0)
            .take(band)
            .for_each(&mut add);
        row.iter()
            .rev()
            .filter(|c| c[3] > 0)
            .take(band)
            .for_each(&mut add);
    }
    for x in 0..w {
        let col = || (0..h).map(|y| &px[y * w + x]);
        col().filter(|c| c[3] > 0).take(band).for_each(&mut add);
        col()
            .rev()
            .filter(|c| c[3] > 0)
            .take(band)
            .for_each(&mut add);
    }
    let median = |h: &[u32; 256]| {
        let mut s = 0;
        h.iter().position(|v| {
            s += v;
            s * 2 >= n
        })
    };
    if n == 0 {
        return None;
    }
    let c = |i: usize| median(&hist[i]).map(|v| v as u8);
    Some([c(0)?, c(1)?, c(2)?, 255])
}

fn measure(img: &Rgba, empty: Option<&Rgba>) -> Result<(Map, usize), CameraError> {
    let (w, h) = (img.w as usize, img.h as usize);
    let k = w.max(h).div_ceil(SIDE).max(1);
    let px = colors(img);
    let nothing = || CameraError::NotFound("obraz stołu jest pusty".into());
    let flat = bed_color(img).ok_or_else(nothing)?;
    let back = empty.map(colors);
    let (mw, mh) = (w / k, h / k);
    if mw < 8 || mh < 8 {
        return Err(nothing());
    }
    let mut m = Map {
        w: mw,
        h: mh,
        v: vec![0.0; mw * mh],
        seen: vec![false; mw * mh],
    };
    for y in 0..mh {
        for x in 0..mw {
            let (mut s, mut n) = (0.0, 0);
            for i in 0..k * k {
                let at = (y * k + i / k) * w + x * k + i % k;
                let c = &px[at];
                let b = back.map_or(&flat, |b| &b[at]);
                if c[3] > 0 && b[3] > 0 {
                    s += differ(c, b);
                    n += 1;
                }
            }
            if n * 2 >= k * k {
                m.v[y * mw + x] = s / n as f32;
                m.seen[y * mw + x] = true;
            }
        }
    }
    Ok((m, k))
}

/// Średnia z okna (2r + 1)² liczona tylko z widzianych punktów.
fn smooth(m: &mut Map, r: usize) {
    if r == 0 {
        return;
    }
    let stride = m.w + 1;
    let mut s = vec![[0f64; 2]; stride * (m.h + 1)];
    for y in 0..m.h {
        let mut row = [0f64; 2];
        for x in 0..m.w {
            let i = y * m.w + x;
            if m.seen[i] {
                row[0] += f64::from(m.v[i]);
                row[1] += 1.0;
            }
            let up = s[y * stride + x + 1];
            s[(y + 1) * stride + x + 1] = [up[0] + row[0], up[1] + row[1]];
        }
    }
    for y in 0..m.h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(m.h));
        for x in 0..m.w {
            if !m.seen[y * m.w + x] {
                continue;
            }
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(m.w));
            let q = |i: usize| {
                s[y1 * stride + x1][i] - s[y0 * stride + x1][i] - s[y1 * stride + x0][i]
                    + s[y0 * stride + x0][i]
            };
            m.v[y * m.w + x] = (q(0) / q(1).max(1.0)) as f32;
        }
    }
}

/// Próg Otsu i różnica średnich po obu jego stronach.
fn threshold(m: &Map) -> Option<(f64, f64)> {
    let mut hist = [0f64; 256];
    for (v, s) in m.v.iter().zip(&m.seen) {
        if *s {
            hist[(*v as usize).min(255)] += 1.0;
        }
    }
    let n: f64 = hist.iter().sum();
    let total: f64 = hist.iter().enumerate().map(|(i, c)| i as f64 * c).sum();
    let (mut c0, mut s0) = (0.0, 0.0);
    let mut best = (0.0, 0.0, 0.0);
    for (i, c) in hist.iter().enumerate() {
        c0 += c;
        s0 += i as f64 * c;
        let c1 = n - c0;
        if c0 == 0.0 || c1 <= 0.0 {
            continue;
        }
        let (a, b) = (s0 / c0, (total - s0) / c1);
        let v = c0 * c1 * (b - a).powi(2);
        if v > best.0 {
            // granica w połowie między średnimi leży na krawędzi materiału
            best = (v, (a + b) / 2.0, b - a);
        }
    }
    (best.0 > 0.0).then_some((best.1, best.2))
}

/// Zamknięte poziomice `v = t` (kwadraty maszerujące, z interpolacją), w pikselach mapy.
fn contours(m: &Map, t: f64) -> Vec<Vec<P2>> {
    // ramka z zer zamyka obrysy na brzegu obrazu
    let (w, h) = (m.w + 2, m.h + 2);
    let at = |x: usize, y: usize| {
        if x == 0 || y == 0 || x > m.w || y > m.h {
            0.0
        } else {
            f64::from(m.v[(y - 1) * m.w + x - 1])
        }
    };
    // krawędź siatki: 2·indeks punktu, +1 dla pionowej
    let id = |x: usize, y: usize, vertical: bool| (y * w + x) * 2 + usize::from(vertical);
    let mut links: HashMap<usize, [usize; 2]> = HashMap::new();
    let none = usize::MAX;
    let mut join = |a: usize, b: usize| {
        for (p, q) in [(a, b), (b, a)] {
            let e = links.entry(p).or_insert([none; 2]);
            e[usize::from(e[0] != none)] = q;
        }
    };
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let c = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
            let on = c.map(|v| v > t);
            let edge = [
                id(x, y, false),
                id(x + 1, y, true),
                id(x, y + 1, false),
                id(x, y, true),
            ];
            let cut: Vec<usize> = (0..4).filter(|i| on[*i] != on[(i + 1) % 4]).collect();
            match cut[..] {
                [a, b] => join(edge[a], edge[b]),
                [_, _, _, _] => {
                    // siodło: o połączeniu decyduje środek oczka
                    let mid = c.iter().sum::<f64>() / 4.0 > t;
                    if on[0] == mid {
                        join(edge[0], edge[1]);
                        join(edge[2], edge[3]);
                    } else {
                        join(edge[3], edge[0]);
                        join(edge[1], edge[2]);
                    }
                }
                _ => {}
            }
        }
    }
    let place = |e: usize| -> P2 {
        let (x, y) = (e / 2 % w, e / 2 / w);
        let (a, b) = if e % 2 == 1 {
            (at(x, y), at(x, y + 1))
        } else {
            (at(x, y), at(x + 1, y))
        };
        let f = if (b - a).abs() < 1e-9 {
            0.5
        } else {
            (t - a) / (b - a)
        };
        // środek piksela (0, 0) mapy leży w (0,5; 0,5)
        let (x, y) = (x as f64 - 0.5, y as f64 - 0.5);
        if e % 2 == 1 {
            [x, y + f]
        } else {
            [x + f, y]
        }
    };
    let mut starts: Vec<usize> = links.keys().copied().collect();
    starts.sort_unstable();
    let mut out = Vec::new();
    for s in starts {
        let Some(mut next) = links.remove(&s).map(|l| l[0]) else {
            continue;
        };
        let mut ring = vec![place(s)];
        let mut prev = s;
        while next != s && next != none {
            ring.push(place(next));
            let Some(l) = links.remove(&next) else { break };
            let to = if l[0] == prev { l[1] } else { l[0] };
            (prev, next) = (next, to);
        }
        if ring.len() >= 4 {
            out.push(ring);
        }
    }
    out
}

pub fn area(p: &[P2]) -> f64 {
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum::<f64>()
        / 2.0
}

/// Środek ciężkości wielokąta.
fn center(p: &[P2]) -> P2 {
    let mut c = [0.0; 2];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let k = a[0] * b[1] - a[1] * b[0];
        c[0] += (a[0] + b[0]) * k;
        c[1] += (a[1] + b[1]) * k;
    }
    let s = 6.0 * area(p);
    [c[0] / s, c[1] / s]
}

pub fn contains(p: &[P2], q: P2) -> bool {
    let mut inside = false;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        if (a[1] > q[1]) != (b[1] > q[1])
            && q[0] < (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

/// Najbliższy punkt obrysu.
fn nearest(p: &[P2], q: P2) -> (P2, f64) {
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0] * d[0] + d[1] * d[1];
            let s = if l > 0.0 {
                (((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let n = [a[0] + d[0] * s, a[1] + d[1] * s];
            (n, (n[0] - q[0]).hypot(n[1] - q[1]))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((q, f64::MAX))
}

/// Punkty rozłożone na obrysie co równą odległość.
fn spread(p: &[P2], step: f64) -> Vec<P2> {
    let mut out = Vec::new();
    let mut left = 0.0;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        while left < l {
            let s = left / l;
            out.push([a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]);
            left += step;
        }
        left -= l;
    }
    out
}

/// Uproszczenie zamkniętego obrysu (Douglas–Peucker) od dwóch odległych punktów.
fn simplify(p: &[P2], tol: f64) -> Vec<P2> {
    let far = (0..p.len())
        .max_by(|a, b| {
            let d = |i: usize| (p[i][0] - p[0][0]).hypot(p[i][1] - p[0][1]);
            d(*a).total_cmp(&d(*b))
        })
        .unwrap_or(0);
    let mut keep = vec![false; p.len() + 1];
    (keep[0], keep[far]) = (true, true);
    let mut todo = vec![(0, far), (far, p.len())];
    while let Some((a, b)) = todo.pop() {
        if b < a + 2 {
            continue;
        }
        let ends = [p[a], p[b % p.len()]];
        let (i, d) = (a + 1..b)
            .map(|i| (i, nearest(&ends, p[i]).1))
            .max_by(|x, y| x.1.total_cmp(&y.1))
            .unwrap_or((a, 0.0));
        if d > tol {
            keep[i] = true;
            todo.extend([(a, i), (i, b)]);
        }
    }
    (0..p.len()).filter(|i| keep[*i]).map(|i| p[i]).collect()
}

fn hull(p: &[P2]) -> Vec<P2> {
    let mut s = p.to_vec();
    s.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |a: P2, b: P2, c: P2| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let half = |it: &mut dyn Iterator<Item = &P2>| {
        let mut o: Vec<P2> = Vec::new();
        for q in it {
            while o.len() > 1 && turn(o[o.len() - 2], o[o.len() - 1], *q) <= 0.0 {
                o.pop();
            }
            o.push(*q);
        }
        o.pop();
        o
    };
    let mut o = half(&mut s.iter());
    o.extend(half(&mut s.iter().rev()));
    o
}

fn extent(p: &[P2], a: f64) -> [f64; 4] {
    let (c, s) = (a.cos(), a.sin());
    p.iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, q| {
            let (u, v) = (q[0] * c + q[1] * s, q[1] * c - q[0] * s);
            [b[0].min(u), b[1].min(v), b[2].max(u), b[3].max(v)]
        })
}

/// Najmniejszy prostokąt; dla prostokątnych arkuszy boki dopasowane do krawędzi.
fn rectangle(p: &[P2]) -> Option<(Rect, bool)> {
    let h = hull(p);
    let (a, b) = (0..h.len())
        .map(|i| {
            let (p, q) = (h[i], h[(i + 1) % h.len()]);
            let a = (q[1] - p[1]).atan2(q[0] - p[0]);
            (a, extent(&h, a))
        })
        .min_by(|x, y| {
            let s = |b: &[f64; 4]| (b[2] - b[0]) * (b[3] - b[1]);
            s(&x.1).total_cmp(&s(&y.1))
        })?;
    let full = (b[2] - b[0]) * (b[3] - b[1]);
    if full <= 0.0 {
        return None;
    }
    // zaokrąglone rogi i drobne wycięcia przy brzegu nie zmieniają kształtu arkusza
    let rectangular = area(p).abs() > 0.965 * full;
    let mut a = a;
    let mut b = b;
    if rectangular {
        let pts = spread(p, 0.5);
        for _ in 0..3 {
            let (c, s) = (a.cos(), a.sin());
            let near = 1.0 + 0.01 * (b[2] - b[0]).min(b[3] - b[1]);
            // prosta w środkowych 80% każdego boku: przesunięcie i nachylenie
            let side = |along: usize, line: f64, lo: f64, hi: f64| {
                let m = (hi - lo) * 0.1;
                let mut n = [0f64; 5];
                for q in &pts {
                    let r = [q[0] * c + q[1] * s, q[1] * c - q[0] * s];
                    let (t, d) = (r[along] - (lo + hi) / 2.0, r[1 - along] - line);
                    if d.abs() > near || r[along] < lo + m || r[along] > hi - m {
                        continue;
                    }
                    for (k, e) in n.iter_mut().zip([1.0, t, d, t * t, t * d]) {
                        *k += e;
                    }
                }
                let det = n[0] * n[3] - n[1] * n[1];
                (det > 1e-9).then(|| {
                    let k = (n[0] * n[4] - n[1] * n[2]) / det;
                    (line + (n[2] - k * n[1]) / n[0], k)
                })
            };
            let (Some(d), Some(u), Some(l), Some(r)) = (
                side(0, b[1], b[0], b[2]),
                side(0, b[3], b[0], b[2]),
                side(1, b[0], b[1], b[3]),
                side(1, b[2], b[1], b[3]),
            ) else {
                break;
            };
            let (w, h) = (b[2] - b[0], b[3] - b[1]);
            // dłuższe boki lepiej wyznaczają obrót
            let turn = ((d.1 + u.1) * w - (l.1 + r.1) * h) / (2.0 * (w + h));
            let mid = [(l.0 + r.0) / 2.0, (d.0 + u.0) / 2.0];
            let size = [r.0 - l.0, u.0 - d.0];
            // środek prostokąta zostaje na miejscu, a obraca się układ
            let (x, y) = (mid[0] * c - mid[1] * s, mid[0] * s + mid[1] * c);
            a += turn.atan();
            let (c, s) = (a.cos(), a.sin());
            let m = [x * c + y * s, y * c - x * s];
            b = [
                m[0] - size[0] / 2.0,
                m[1] - size[1] / 2.0,
                m[0] + size[0] / 2.0,
                m[1] + size[1] / 2.0,
            ];
        }
    }
    let (c, s) = (a.cos(), a.sin());
    let at = |u: f64, v: f64| [u * c - v * s, u * s + v * c];
    let mut corners = [
        at(b[0], b[1]),
        at(b[2], b[1]),
        at(b[2], b[3]),
        at(b[0], b[3]),
    ];
    let mut size = [b[2] - b[0], b[3] - b[1]];
    let mut deg = a.to_degrees().rem_euclid(360.0);
    while deg > 45.0 && deg <= 315.0 {
        deg -= 90.0;
        size.swap(0, 1);
        corners.rotate_right(1);
    }
    if deg > 315.0 {
        deg -= 360.0;
    }
    Some((
        Rect {
            corners,
            size,
            angle: deg,
        },
        rectangular,
    ))
}

/// Szuka materiału na obrazie stołu. `empty` = obraz pustego stołu z tego samego miejsca; bez
/// niego barwę stołu wyznacza brzeg obrazu. Arkusze są od największego.
pub fn sheets(
    img: &Rgba,
    empty: Option<&Rgba>,
    bed: Bed,
    o: &Options,
) -> Result<Vec<Sheet>, CameraError> {
    if empty.is_some_and(|e| (e.w, e.h) != (img.w, img.h)) {
        return Err(CameraError::Invalid(
            "obraz pustego stołu ma inny rozmiar — zrób go ponownie".into(),
        ));
    }
    let (mut m, k) = measure(img, empty)?;
    let ppm = bed.px_per_mm / k as f64;
    smooth(&mut m, (o.smooth * ppm / 2.0).round() as usize);
    let none = || {
        CameraError::NotFound(
            "nie widać materiału: ma barwę zbliżoną do stołu — popraw światło albo zapamiętaj obraz pustego stołu"
                .into(),
        )
    };
    let (t, gap) = threshold(&m).ok_or_else(none)?;
    if gap < CONTRAST {
        return Err(none());
    }
    let edge = |p: &P2| {
        let (x, y) = (p[0].floor() as isize, p[1].floor() as isize);
        (-1..=1).any(|j| {
            (-1..=1).any(|i| {
                let (x, y) = (x + i, y + j);
                x < 0
                    || y < 0
                    || x >= m.w as isize
                    || y >= m.h as isize
                    || !m.seen[y as usize * m.w + x as usize]
            })
        })
    };
    let mm = |p: &P2| [bed.bbox[0] + p[0] / ppm, bed.bbox[3] - p[1] / ppm];
    let small = o.min_hole.min(o.min_area) * ppm * ppm;
    let mut rings: Vec<(Vec<P2>, f64, bool)> = contours(&m, t)
        .into_iter()
        .filter(|r| area(r).abs() >= small)
        .map(|r| {
            let clipped = r.iter().filter(|p| edge(p)).count() > 2;
            let r: Vec<P2> = r.iter().map(mm).collect();
            let a = area(&r).abs();
            (r, a, clipped)
        })
        .collect();
    rings.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out: Vec<Sheet> = Vec::new();
    // indeks obrysu zewnętrznego → arkusz
    let mut of: HashMap<usize, usize> = HashMap::new();
    for i in 0..rings.len() {
        let (r, a, clipped) = &rings[i];
        let around: Vec<usize> = (0..i).filter(|j| contains(&rings[*j].0, r[0])).collect();
        if around.len() % 2 == 1 {
            // dziura należy do najmniejszego obrysu, który ją otacza
            let sheet = around.last().and_then(|j| of.get(j));
            if let (Some(s), true) = (sheet, *a >= o.min_hole) {
                out[*s].holes.push(simplify(r, 0.7 / ppm));
                out[*s].area -= a;
            }
        } else if *a >= o.min_area {
            let Some((rect, rectangular)) = rectangle(r) else {
                continue;
            };
            of.insert(i, out.len());
            out.push(Sheet {
                outline: simplify(r, 0.7 / ppm),
                holes: Vec::new(),
                area: *a,
                rect,
                rectangular,
                clipped: *clipped,
            });
        }
    }
    if out.is_empty() {
        return Err(none());
    }
    Ok(out)
}

impl Sheet {
    /// Czy punkt leży na materiale, a nie w wyciętym miejscu.
    pub fn covers(&self, p: P2) -> bool {
        contains(&self.outline, p) && !self.holes.iter().any(|h| contains(h, p))
    }
}

/// Przesunięcie arkusza między dwoma obrazami.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moved {
    pub matrix: Affine,
    /// Średni błąd dopasowania obrysów, mm.
    pub rms: f64,
    /// Obrys pasuje też po innym obrocie; wybrano najmniejszy.
    pub ambiguous: bool,
}

/// Obrót i przesunięcie, które przenosi arkusz `from` na `to`.
pub fn track(from: &Sheet, to: &Sheet) -> Result<Moved, CameraError> {
    let around: f64 = {
        let p = &from.outline;
        (0..p.len())
            .map(|i| {
                let q = p[(i + 1) % p.len()];
                (p[i][0] - q[0]).hypot(p[i][1] - q[1])
            })
            .sum()
    };
    let pts = spread(&from.outline, (around / 240.0).max(0.1));
    let point = |p: P2| Point::new(p[0], p[1]);
    let near = |m: Affine| -> Vec<(Point, Point)> {
        pts.iter()
            .map(|p| {
                let q = m * point(*p);
                (point(*p), point(nearest(&to.outline, [q.x, q.y]).0))
            })
            .collect()
    };
    let rms = |m: Affine, pairs: &[(Point, Point)]| {
        let s: f64 = pairs
            .iter()
            .map(|(p, q)| (m * *p).distance_squared(*q))
            .sum();
        (s / pairs.len() as f64).sqrt()
    };
    // co 5 stopni wokół środków ciężkości, a potem dokładnie od najlepszych początków
    let (a, b) = (center(&from.outline), center(&to.outline));
    let rough: Vec<(Affine, f64)> = (0..72)
        .map(|i| {
            let m = Affine::translate((b[0], b[1]))
                * Affine::rotate(f64::from(i * 5).to_radians())
                * Affine::translate((-a[0], -a[1]));
            (m, rms(m, &near(m)))
        })
        .collect();
    let mut tries: Vec<(Affine, f64)> = Vec::new();
    for i in 0..72 {
        let (mut m, mut e) = rough[i];
        if e > rough[(i + 1) % 72].1 || e > rough[(i + 71) % 72].1 {
            continue;
        }
        for _ in 0..60 {
            let Some(next) = fit(&near(m), Model::Rigid) else {
                break;
            };
            let better = rms(next, &near(next));
            if better > e - 1e-6 {
                break;
            }
            (m, e) = (next, better);
        }
        let angle = |m: &Affine| parts(*m).rotation;
        let known = tries
            .iter()
            .any(|t| ((angle(&t.0) - angle(&m) + 180.0).rem_euclid(360.0) - 180.0).abs() < 1.0);
        if !known {
            tries.push((m, e));
        }
    }
    let best = tries.iter().map(|t| t.1).fold(f64::MAX, f64::min);
    if best > SAME {
        return Err(CameraError::NotFound(format!(
            "obrys nie pasuje do zapamiętanego arkusza (średnia różnica {best:.1} mm) — to inny kawałek albo coś go zasłania"
        )));
    }
    tries.retain(|t| t.1 <= best * 1.3 + 0.2);
    // wycięte miejsca rozstrzygają o obrocie; nowe otwory niczego nie zmieniają
    if !to.holes.is_empty() {
        let marks: Vec<P2> = from.holes.iter().flat_map(|h| spread(h, 2.0)).collect();
        let miss = |m: &Affine| {
            let far = |p: &P2| {
                let q = *m * point(*p);
                let to = to.holes.iter().map(|h| nearest(h, [q.x, q.y]).1);
                to.fold(f64::MAX, f64::min)
            };
            marks.iter().map(far).sum::<f64>() / marks.len().max(1) as f64
        };
        let least = tries.iter().map(|t| miss(&t.0)).fold(f64::MAX, f64::min);
        tries.retain(|t| miss(&t.0) <= least + SAME);
    }
    let turn = |m: &Affine| parts(*m).rotation.abs();
    let ambiguous = tries.len() > 1;
    let (matrix, rms) = tries
        .into_iter()
        .min_by(|a, b| turn(&a.0).total_cmp(&turn(&b.0)))
        .expect("co najmniej jedno dopasowanie");
    Ok(Moved {
        matrix,
        rms,
        ambiguous,
    })
}
