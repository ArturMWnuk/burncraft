//! Trasowanie obrazu na ścieżki (ADR 0018 §3): kontury obszarów z położeniem krawędzi
//! między pikselami albo linia środkowa kresek (ścienianie: Zhang i Suen 1984).

use std::sync::Arc;

use bc_doc::{ImageMode, ImageSettings};
use bc_geom::{Affine, BezPath, Point};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::decoded::Decoded;
use crate::fit::{fit, Fit};
use crate::raster::{Placement, Raster};
use crate::ImageError;

/// Większe obrazy są trasowane po pomniejszeniu.
const MAX_TRACE: f64 = 64e6;
/// Najwięcej punktów konturów: więcej daje tylko szum.
const MAX_POINTS: usize = 40_000_000;

/// Parametry trasowania. Odległości i powierzchnie w pikselach obrazu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TraceOptions {
    /// Trasowane są piksele ciemniejsze od progu, 1–255.
    pub threshold: u8,
    /// Odcięcie: piksele ciemniejsze od tej jasności są pomijane (0 = żadne). Razem
    /// z progiem wybiera pasmo odcieni.
    pub cutoff: u8,
    /// Wygładzanie 0–100: im więcej, tym ostrzejsze załamanie jest jeszcze łukiem;
    /// 100 = bez narożników.
    pub smoothness: f64,
    /// Optymalizacja 0,05–10 px: dopuszczalna odchyłka krzywych, więcej = mniej węzłów.
    pub optimize: f64,
    /// Pomijane plamki i dziurki o mniejszej powierzchni, px.
    pub ignore: u32,
    /// Linia środkowa kresek zamiast obrysu.
    pub centerline: bool,
    /// Szkic albo skan z nierównym światłem: próg względem otoczenia piksela.
    pub sketch: bool,
}

impl Default for TraceOptions {
    fn default() -> Self {
        TraceOptions {
            threshold: 128,
            cutoff: 0,
            smoothness: 50.0,
            optimize: 0.5,
            ignore: 2,
            centerline: false,
            sketch: false,
        }
    }
}

impl TraceOptions {
    pub fn validate(&self) -> Result<(), String> {
        if self.threshold == 0 {
            return Err("threshold: 1–255".into());
        }
        if self.cutoff >= self.threshold {
            return Err("cutoff musi być mniejsze niż threshold".into());
        }
        if !(0.0..=100.0).contains(&self.smoothness) {
            return Err("smoothness: 0–100".into());
        }
        if !(0.05..=10.0).contains(&self.optimize) {
            return Err("optimize: 0,05–10".into());
        }
        Ok(())
    }
}

/// Wynik trasowania w pikselach przyciętego obrazu (po lustrze), y w dół.
#[derive(Debug, Clone)]
pub struct Traced {
    pub path: BezPath,
    /// Rozmiar przyciętego obrazu.
    pub size: [u32; 2],
    pub nodes: usize,
    pub contours: usize,
    /// Ile razy pomniejszono obraz przed trasowaniem (1 = wcale).
    pub reduced: f64,
}

/// Trasuje obraz po korektach `s` (z przycięciem, lustrem i maską). Maska ma tu być
/// w pikselach przyciętego obrazu, a nie w mm obiektu.
pub fn trace(
    src: &Arc<Decoded>,
    s: &ImageSettings,
    o: &TraceOptions,
) -> Result<Traced, ImageError> {
    o.validate().map_err(ImageError::Invalid)?;
    let [_, _, cw, ch] = s.crop.unwrap_or([0, 0, src.width, src.height]);
    let (w, h) = (f64::from(cw), f64::from(ch));
    let step = (w * h / MAX_TRACE).sqrt().max(1.0);
    // te same korekty co do wypalania, piksel siatki = piksel obrazu
    let mut s = ImageSettings {
        mode: ImageMode::Grayscale,
        dpi: None,
        power_curve: Vec::new(),
        ..s.clone()
    };
    if s.pass_through {
        s = ImageSettings {
            mode: ImageMode::Grayscale,
            crop: s.crop,
            mask: s.mask,
            mirror_x: s.mirror_x,
            mirror_y: s.mirror_y,
            ..Default::default()
        };
    }
    let p = Placement {
        w,
        h,
        affine: Affine::IDENTITY,
    };
    let r = Raster::new(src.clone(), &s, &p, step, 0.0)?;
    let img = Gray {
        w: r.cols() as usize,
        h: r.rows() as usize,
        px: r.render(),
    };
    let mut ink = if o.sketch {
        img.local_ink(o.threshold)
    } else {
        img.px
            .iter()
            .map(|&v| v >= o.cutoff && v < o.threshold)
            .collect()
    };
    let f = Fit {
        corner: if o.smoothness >= 100.0 {
            180.0
        } else {
            30.0 + 0.6 * o.smoothness
        },
        tolerance: o.optimize,
    };
    let mut out = Traced {
        path: BezPath::new(),
        size: [cw, ch],
        nodes: 0,
        contours: 0,
        reduced: step,
    };
    let mut add = |pts: &[Point], closed: bool| {
        let n = fit(pts, closed, &f, &mut out.path);
        out.nodes += n;
        out.contours += usize::from(n > 0);
    };
    if o.centerline {
        despeckle(&mut ink, img.w, img.h, o.ignore as usize);
        for (pts, closed) in skeleton(&ink, img.w, img.h) {
            add(&pts, closed);
        }
    } else {
        let cross = |a: u8, b: u8| {
            // położenie krawędzi między środkiem piksela trasowanego (a) i pominiętego (b)
            let (a, b) = (f64::from(a), f64::from(b));
            let level = if b > a {
                f64::from(o.threshold) - 0.5
            } else {
                f64::from(o.cutoff) - 0.5
            };
            if o.sketch || a == b {
                0.5
            } else {
                ((level - a) / (b - a)).clamp(0.0, 1.0)
            }
        };
        contours(&img, &ink, &cross, &mut |pts| {
            if area(pts) >= f64::from(o.ignore) {
                add(pts, true);
            }
        })?;
    }
    if step > 1.0 {
        out.path.apply_affine(Affine::scale(step));
    }
    Ok(out)
}

struct Gray {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Gray {
    /// Kreska = piksel wyraźnie ciemniejszy od średniej z okna wokół niego.
    fn local_ink(&self, threshold: u8) -> Vec<bool> {
        let (w, h) = (self.w, self.h);
        let r = (w.max(h) / 24).clamp(15, 64);
        let k = 1.0 - 0.3 * (255.0 - f64::from(threshold)) / 255.0;
        let mut cols = vec![0u32; w];
        let row = |y: usize| &self.px[y * w..(y + 1) * w];
        for y in 0..r.min(h) {
            cols.iter_mut()
                .zip(row(y))
                .for_each(|(c, v)| *c += u32::from(*v));
        }
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            if y + r < h {
                cols.iter_mut()
                    .zip(row(y + r))
                    .for_each(|(c, v)| *c += u32::from(*v));
            }
            if y > r {
                cols.iter_mut()
                    .zip(row(y - r - 1))
                    .for_each(|(c, v)| *c -= u32::from(*v));
            }
            let rows = (y + r).min(h - 1) - y.saturating_sub(r) + 1;
            let mut sum: u64 = cols[..r.min(w)].iter().map(|&c| u64::from(c)).sum();
            for (x, &v) in row(y).iter().enumerate() {
                if x + r < w {
                    sum += u64::from(cols[x + r]);
                }
                if x > r {
                    sum -= u64::from(cols[x - r - 1]);
                }
                let n = rows * ((x + r).min(w - 1) - x.saturating_sub(r) + 1);
                out.push(f64::from(v) < sum as f64 / n as f64 * k);
            }
        }
        out
    }
}

fn area(p: &[Point]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i].to_vec2().cross(p[(i + 1) % n].to_vec2()))
        .sum::<f64>()
        .abs()
        / 2.0
}

/// Obchodzi brzegi obszarów (stykające się rogami są połączone), obszar po prawej stronie.
/// Każda krawędź piksela daje jeden punkt przesunięty do miejsca przejścia jasności.
fn contours(
    img: &Gray,
    ink: &[bool],
    cross: &dyn Fn(u8, u8) -> f64,
    found: &mut dyn FnMut(&[Point]),
) -> Result<(), ImageError> {
    let (w, h) = (img.w as isize, img.h as isize);
    let at = |x: isize, y: isize| x >= 0 && y >= 0 && x < w && y < h;
    let on = |x: isize, y: isize| at(x, y) && ink[(y * w + x) as usize];
    // odwiedzone górne krawędzie pikseli
    let mut seen = vec![0u64; ink.len().div_ceil(64)];
    let mut pts = Vec::new();
    let mut total = 0;
    for sy in 0..h {
        for sx in 0..w {
            let i = (sy * w + sx) as usize;
            if !ink[i] || on(sx, sy - 1) || seen[i / 64] >> (i % 64) & 1 == 1 {
                continue;
            }
            pts.clear();
            // kierunki: 0 prawo, 1 dół, 2 lewo, 3 góra
            let (mut x, mut y, mut d) = (sx, sy, 0u8);
            loop {
                // piksel obszaru, piksel poza nim i następny wierzchołek
                let (a, b, nx, ny) = match d {
                    0 => ((x, y), (x, y - 1), x + 1, y),
                    1 => ((x - 1, y), (x, y), x, y + 1),
                    2 => ((x - 1, y - 1), (x - 1, y), x - 1, y),
                    _ => ((x, y - 1), (x - 1, y - 1), x, y - 1),
                };
                if d == 0 {
                    let i = (y * w + x) as usize;
                    seen[i / 64] |= 1 << (i % 64);
                }
                let v = |p: (isize, isize)| img.px[(p.1 * w + p.0) as usize];
                let t = if at(b.0, b.1) { cross(v(a), v(b)) } else { 0.5 };
                pts.push(Point::new(
                    a.0 as f64 + 0.5 + t * (b.0 - a.0) as f64,
                    a.1 as f64 + 0.5 + t * (b.1 - a.1) as f64,
                ));
                (x, y) = (nx, ny);
                let (right, left) = match d {
                    0 => ((x, y), (x, y - 1)),
                    1 => ((x - 1, y), (x, y)),
                    2 => ((x - 1, y - 1), (x - 1, y)),
                    _ => ((x, y - 1), (x - 1, y - 1)),
                };
                if on(left.0, left.1) {
                    d = (d + 3) % 4;
                } else if !on(right.0, right.1) {
                    d = (d + 1) % 4;
                }
                if (x, y, d) == (sx, sy, 0) {
                    break;
                }
            }
            total += pts.len();
            if total > MAX_POINTS {
                return Err(ImageError::TooLarge(
                    "za dużo szczegółów do trasowania — wygładź obraz albo zmień próg".into(),
                ));
            }
            found(&pts);
        }
    }
    Ok(())
}

/// Usuwa plamki i dziurki o powierzchni poniżej `min` pikseli.
fn despeckle(ink: &mut [bool], w: usize, h: usize, min: usize) {
    if min < 2 {
        return;
    }
    let mut seen = vec![false; ink.len()];
    let mut part = Vec::new();
    for s in 0..ink.len() {
        if seen[s] {
            continue;
        }
        let v = ink[s];
        part.clear();
        part.push(s);
        seen[s] = true;
        let mut k = 0;
        while k < part.len() {
            let (x, y) = ((part[k] % w) as isize, (part[k] / w) as isize);
            k += 1;
            for (dx, dy) in RING {
                // tło łączy się tylko bokami
                if !v && dx != 0 && dy != 0 {
                    continue;
                }
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                let n = ny as usize * w + nx as usize;
                if !seen[n] && ink[n] == v {
                    seen[n] = true;
                    part.push(n);
                }
            }
        }
        if part.len() < min {
            part.iter().for_each(|&i| ink[i] = !v);
        }
    }
}

/// Sąsiedzi zgodnie z ruchem wskazówek zegara od górnego.
const RING: [(isize, isize); 8] = [
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
];

/// Linie środkowe: łamane przez środki pikseli szkieletu; `true` = zamknięta.
fn skeleton(ink: &[bool], w: usize, h: usize) -> Vec<(Vec<Point>, bool)> {
    // ramka z tła upraszcza sprawdzanie sąsiadów
    let (gw, gh) = (w + 2, h + 2);
    let mut g = vec![false; gw * gh];
    for y in 0..h {
        g[(y + 1) * gw + 1..(y + 1) * gw + 1 + w].copy_from_slice(&ink[y * w..(y + 1) * w]);
    }
    let off = RING.map(|(x, y)| y * gw as isize + x);
    let near = |i: usize, k: usize| (i as isize + off[k]) as usize;
    // odległość od tła: do odróżnienia odrostów od prawdziwych odgałęzień
    let depth = thickness(&g, gw);
    // ścienianie: tylko piksele, których otoczenie się zmieniło
    let removable = [0, 1].map(|phase| std::array::from_fn(|p| removable(phase, p)));
    let removable: &[[bool; 256]; 2] = &removable;
    let mut active: Vec<usize> = (0..g.len()).filter(|&i| g[i]).collect();
    let mut queued = vec![false; g.len()];
    while !active.is_empty() {
        let mut next = Vec::new();
        for (phase, removable) in removable.iter().enumerate() {
            let drop: Vec<usize> = active
                .iter()
                .copied()
                .filter(|&i| {
                    if !g[i] {
                        return false;
                    }
                    let (up, mid, down) = (&g[i - gw - 1..], &g[i - 1..], &g[i + gw - 1..]);
                    let p = usize::from(up[1])
                        | usize::from(up[2]) << 1
                        | usize::from(mid[2]) << 2
                        | usize::from(down[2]) << 3
                        | usize::from(down[1]) << 4
                        | usize::from(down[0]) << 5
                        | usize::from(mid[0]) << 6
                        | usize::from(up[0]) << 7;
                    removable[p]
                })
                .collect();
            for &i in &drop {
                g[i] = false;
            }
            for &i in &drop {
                for k in 0..8 {
                    let n = near(i, k);
                    if g[n] && !queued[n] {
                        queued[n] = true;
                        next.push(n);
                    }
                }
            }
            if phase == 0 {
                // druga faza patrzy też na sąsiadów usuniętych pikseli; powtórzenia nie
                // szkodzą, bo o wszystkich pikselach fazy decyduje ten sam stan
                active.extend(next.iter().copied());
            }
        }
        for &i in &next {
            queued[i] = false;
        }
        active = next;
    }
    thin_corners(&mut g, &off);
    let (mut lines, thick) = walk_lines(&g, gw, &off, &depth);
    prune(&mut lines, &thick);
    join(lines, thick.len())
}

/// Warunek Zhanga i Suena dla układu sąsiadów `p` (bity w kolejności [`RING`]).
fn removable(phase: usize, p: usize) -> bool {
    let on = |k: usize| p >> (k % 8) & 1 == 1;
    let edges = (0..8).filter(|&k| !on(k) && on(k + 1)).count();
    let inside = if phase == 0 {
        (on(2) && on(4)) && (on(0) || on(6))
    } else {
        (on(0) && on(6)) && (on(2) || on(4))
    };
    (2..=6).contains(&p.count_ones()) && edges == 1 && !inside
}

/// Odległość od tła w pikselach (kroki 3 bokiem i 4 po skosie, podzielone przez 3).
fn thickness(g: &[bool], gw: usize) -> Vec<u16> {
    let mut d: Vec<u16> = g
        .iter()
        .map(|&v| if v { u16::MAX / 2 } else { 0 })
        .collect();
    let n = d.len();
    for i in gw..n - gw {
        if g[i] {
            d[i] = d[i]
                .min(d[i - 1] + 3)
                .min(d[i - gw] + 3)
                .min(d[i - gw - 1] + 4)
                .min(d[i - gw + 1] + 4);
        }
    }
    for i in (gw..n - gw).rev() {
        if g[i] {
            d[i] = d[i]
                .min(d[i + 1] + 3)
                .min(d[i + gw] + 3)
                .min(d[i + gw + 1] + 4)
                .min(d[i + gw - 1] + 4);
        }
    }
    d.iter_mut().for_each(|v| *v = v.div_ceil(3));
    d
}

/// Usuwa schodki: piksel narożny linii o grubości jednego piksela nie jest potrzebny do
/// jej ciągłości, a udaje rozgałęzienie.
fn thin_corners(g: &mut [bool], off: &[isize; 8]) {
    for i in 0..g.len() {
        if !g[i] {
            continue;
        }
        let p: [bool; 8] = std::array::from_fn(|k| g[(i as isize + off[k]) as usize]);
        for k in [0, 2, 4, 6] {
            // sąsiedzi z dwóch boków, nic po przeciwnej stronie
            let (a, b) = (p[k], p[(k + 2) % 8]);
            if a && b && !p[(k + 4) % 8] && !p[(k + 5) % 8] && !p[(k + 6) % 8] {
                g[i] = false;
                break;
            }
        }
    }
}

/// Kreska szkieletu; `ends` = węzeł na początku i końcu, `None` = wolny koniec.
struct Line {
    pts: Vec<Point>,
    ends: [Option<usize>; 2],
}

/// Kreski szkieletu i grubość rysunku w węzłach. Stykające się piksele rozgałęzienia to
/// jeden węzeł w ich środku.
fn walk_lines(g: &[bool], gw: usize, off: &[isize; 8], depth: &[u16]) -> (Vec<Line>, Vec<f64>) {
    let at = |i: usize| Point::new((i % gw) as f64 - 0.5, (i / gw) as f64 - 0.5);
    let nb = |i: usize| {
        let mut v = [0usize; 8];
        let mut n = 0;
        for o in off {
            let k = (i as isize + o) as usize;
            if g[k] {
                v[n] = k;
                n += 1;
            }
        }
        (v, n)
    };
    let pixels: Vec<usize> = (0..g.len()).filter(|&i| g[i]).collect();
    let mut node: std::collections::HashMap<usize, usize> = Default::default();
    let (mut centers, mut thick, mut members) = (Vec::new(), Vec::new(), Vec::new());
    for &i in &pixels {
        if nb(i).1 < 3 || node.contains_key(&i) {
            continue;
        }
        let id = centers.len();
        let mut part = vec![i];
        node.insert(i, id);
        let mut k = 0;
        while k < part.len() {
            let (v, n) = nb(part[k]);
            k += 1;
            for &q in &v[..n] {
                if nb(q).1 >= 3 && !node.contains_key(&q) {
                    node.insert(q, id);
                    part.push(q);
                }
            }
        }
        let sum = part
            .iter()
            .fold(bc_geom::Vec2::ZERO, |s, &q| s + at(q).to_vec2());
        centers.push((sum / part.len() as f64).to_point());
        thick.push(
            part.iter()
                .map(|&q| f64::from(depth[q]))
                .fold(0.0, f64::max),
        );
        members.push(part);
    }
    let mut seen = vec![false; g.len()];
    let mut out = Vec::new();
    // od piksela `c` przez kolejne sąsiednie aż do końca albo węzła
    let mut go = |from: Option<usize>, prev: usize, c: usize, seen: &mut Vec<bool>| {
        let mut l = Line {
            pts: from.map(|n| centers[n]).into_iter().collect(),
            ends: [from, None],
        };
        let (mut prev, mut c) = (prev, c);
        loop {
            seen[c] = true;
            l.pts.push(at(c));
            let (v, n) = nb(c);
            let next = v[..n]
                .iter()
                .copied()
                .filter(|&q| q != prev)
                // wyjście z węzła nie wraca do niego sąsiednim pikselem
                .filter(|q| l.pts.len() > 2 || from.is_none() || node.get(q) != from.as_ref())
                .find(|q| !seen[*q]);
            let Some(q) = next else {
                break;
            };
            if let Some(&n) = node.get(&q) {
                l.pts.push(centers[n]);
                l.ends[1] = Some(n);
                break;
            }
            (prev, c) = (c, q);
        }
        out.push(l);
    };
    for (id, part) in members.iter().enumerate() {
        for &i in part {
            let (v, n) = nb(i);
            for &q in &v[..n] {
                if !node.contains_key(&q) && !seen[q] {
                    go(Some(id), i, q, &mut seen);
                }
            }
        }
    }
    for closed in [false, true] {
        for &i in &pixels {
            if !seen[i] && !node.contains_key(&i) && (closed || nb(i).1 < 2) {
                go(None, i, i, &mut seen);
            }
        }
    }
    (out, thick)
}

/// Odrosty krótsze od grubości kreski to ślad ścieniania, a nie rysunek.
fn prune(lines: &mut Vec<Line>, thick: &[f64]) {
    lines.retain(|l| {
        let n = l.pts.len() as f64;
        match l.ends {
            [Some(a), Some(b)] => a != b || n > 6.0,
            [Some(a), None] | [None, Some(a)] => n > 1.5 * thick[a] + 2.0,
            _ => true,
        }
    });
}

/// Łączy kreski w węzłach: dwie zawsze, z większej liczby pary biegnące najbardziej
/// prosto. Linia przechodząca przez skrzyżowanie zostaje jedną ścieżką.
fn join(lines: Vec<Line>, nodes: usize) -> Vec<(Vec<Point>, bool)> {
    let mut at: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nodes];
    for (i, l) in lines.iter().enumerate() {
        for (e, n) in l.ends.iter().enumerate() {
            if let Some(n) = n {
                at[*n].push((i, e));
            }
        }
    }
    let dir = |(i, e): (usize, usize)| {
        let p = &lines[i].pts;
        let k = (p.len() - 1).min(8);
        let v = if e == 0 {
            p[k] - p[0]
        } else {
            p[p.len() - 1 - k] - p[p.len() - 1]
        };
        v / v.hypot().max(1e-9)
    };
    let mut link: std::collections::HashMap<(usize, usize), (usize, usize)> = Default::default();
    for ends in &at {
        let mut pairs = Vec::new();
        for (k, &a) in ends.iter().enumerate() {
            for &b in &ends[k + 1..] {
                let c = dir(a).dot(dir(b));
                if ends.len() == 2 || c < -0.7 {
                    pairs.push((c, a, b));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, a, b) in pairs {
            if !link.contains_key(&a) && !link.contains_key(&b) {
                link.insert(a, b);
                link.insert(b, a);
            }
        }
    }
    let mut done = vec![false; lines.len()];
    let mut out = Vec::new();
    // najpierw łańcuchy zaczynające się wolnym końcem, potem pętle
    for loops in [false, true] {
        for i in 0..lines.len() {
            if done[i] {
                continue;
            }
            let free = [0, 1].into_iter().find(|&e| !link.contains_key(&(i, e)));
            let Some(from) = free.or(loops.then_some(0)) else {
                continue;
            };
            let mut chain: Vec<Point> = Vec::new();
            let (mut k, mut enter) = (i, from);
            loop {
                done[k] = true;
                let l = &lines[k].pts;
                let skip = usize::from(!chain.is_empty());
                if enter == 1 {
                    chain.extend(l.iter().rev().skip(skip));
                } else {
                    chain.extend(l.iter().skip(skip));
                }
                match link.get(&(k, 1 - enter)) {
                    Some(&(n, e)) if !done[n] => (k, enter) = (n, e),
                    _ => break,
                }
            }
            // pętla kończy się obok początku albo w tym samym węźle
            let gap = chain[0].distance(chain[chain.len() - 1]);
            let closed = chain.len() > 4 && gap < 1.5;
            if closed && gap < 1e-9 {
                chain.pop();
            }
            out.push((chain, closed));
        }
    }
    out
}
