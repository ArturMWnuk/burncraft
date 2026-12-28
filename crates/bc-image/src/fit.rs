//! Gładka ścieżka przez gęste punkty (ADR 0018 §3): narożniki, odcinki proste i krzywe
//! Béziera dopasowane metodą najmniejszych kwadratów (P. J. Schneider, „An Algorithm for
//! Automatically Fitting Digitized Curves”, Graphics Gems, 1990).

use bc_geom::{BezPath, Point, Vec2};

/// Długość odcinka, na której mierzony jest kierunek przy narożniku, px.
const REACH: f64 = 4.0;

pub(crate) struct Fit {
    /// Załamanie w stopniach, od którego punkt jest narożnikiem; ≥ 180 = bez narożników.
    pub corner: f64,
    /// Dopuszczalna odchyłka krzywej od punktów, px.
    pub tolerance: f64,
}

/// Dopisuje do `out` ścieżkę przez `pts` (ostatni punkt ≠ pierwszy także dla zamkniętej).
/// Zwraca liczbę węzłów.
pub(crate) fn fit(pts: &[Point], closed: bool, o: &Fit, out: &mut BezPath) -> usize {
    let n = pts.len();
    if n < 2 {
        return 0;
    }
    let corners = corners(pts, closed, o.corner);
    let smooth = smoothed(pts, closed, &corners);
    // fragmenty między narożnikami: indeksy rosnące, dla zamkniętej przez początek
    let mut stops = corners.clone();
    if !closed {
        stops.retain(|&i| i != 0 && i != n - 1);
        stops.insert(0, 0);
        stops.push(n - 1);
    } else if stops.is_empty() {
        // gładka pętla: szew w dowolnym punkcie, z tym samym kierunkiem po obu stronach
        let mut p: Vec<Point> = smooth.clone();
        p.push(smooth[0]);
        let k = (n / 8).clamp(1, 4);
        let t = smooth[k] - smooth[n - k];
        let t = if t.hypot() > 1e-9 {
            t.normalize()
        } else {
            Vec2::new(1.0, 0.0)
        };
        out.move_to(p[0]);
        let k = cubic(&p, t, -t, o.tolerance, 0, out);
        out.close_path();
        return k;
    }
    let at: Vec<Point> = stops
        .iter()
        .map(|&i| {
            if corners.contains(&i) {
                sharp(pts, closed, i)
            } else {
                smooth[i]
            }
        })
        .collect();
    out.move_to(at[0]);
    let m = stops.len();
    let mut nodes = usize::from(!closed);
    for s in 0..if closed { m } else { m - 1 } {
        let (a, b) = (stops[s], stops[(s + 1) % m]);
        let len = if b > a { b - a } else { b + n - a };
        let mut p = vec![at[s]];
        p.extend((1..len).map(|i| smooth[(a + i) % n]));
        p.push(at[(s + 1) % m]);
        nodes += segment(&p, o.tolerance, out);
    }
    if closed {
        out.close_path();
    }
    nodes
}

fn segment(p: &[Point], tol: f64, out: &mut BezPath) -> usize {
    let (a, b) = (p[0], p[p.len() - 1]);
    let d = b - a;
    let len = d.hypot();
    // prosta ma pierwszeństwo: przy ostrym narożniku punkty ścięcia mogą odstawać o pół piksela
    let line = len > 1e-9
        && p[1..p.len() - 1]
            .iter()
            .all(|&q| (d.cross(q - a) / len).abs() <= tol.max(0.3));
    if line || p.len() < 3 {
        out.line_to(b);
        return 1;
    }
    let t1 = tangent(p.iter().copied());
    let t2 = tangent(p.iter().rev().copied());
    cubic(p, t1, t2, tol, 0, out)
}

/// Kierunek początku: średnia z punktów w zasięgu [`REACH`].
fn tangent(p: impl Iterator<Item = Point>) -> Vec2 {
    let mut sum = Vec2::ZERO;
    let mut first = None;
    for q in p {
        let Some(a) = first else {
            first = Some(q);
            continue;
        };
        let d: Vec2 = q - a;
        if d.hypot() > REACH && sum != Vec2::ZERO {
            break;
        }
        sum += d;
    }
    if sum.hypot() > 1e-9 {
        sum.normalize()
    } else {
        Vec2::new(1.0, 0.0)
    }
}

/// Punkt oddalony o `reach` px wzdłuż konturu od `i` (`dir` = ±1).
fn walk(pts: &[Point], closed: bool, i: usize, dir: isize, reach: f64) -> usize {
    let n = pts.len() as isize;
    let (mut k, mut len) = (i as isize, 0.0);
    for _ in 1..n {
        let next = if closed {
            (k + dir).rem_euclid(n)
        } else {
            k + dir
        };
        if next < 0 || next >= n {
            break;
        }
        len += pts[k as usize].distance(pts[next as usize]);
        k = next;
        if len >= reach {
            break;
        }
    }
    k as usize
}

fn corners(pts: &[Point], closed: bool, limit: f64) -> Vec<usize> {
    let n = pts.len();
    if limit >= 180.0 || n < 4 {
        return Vec::new();
    }
    let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    // małe kontury: krótszy zasięg, żeby kółko nie wyglądało jak wielokąt
    let reach = REACH.min(total / 8.0);
    let turn: Vec<f64> = (0..n)
        .map(|i| {
            if !closed && (i == 0 || i == n - 1) {
                return 0.0;
            }
            let (a, b) = (
                pts[i] - pts[walk(pts, closed, i, -1, reach)],
                pts[walk(pts, closed, i, 1, reach)] - pts[i],
            );
            a.cross(b).atan2(a.dot(b)).abs().to_degrees()
        })
        .collect();
    let mut order: Vec<usize> = (0..n).filter(|&i| turn[i] > limit).collect();
    order.sort_by(|&a, &b| turn[b].total_cmp(&turn[a]).then(a.cmp(&b)));
    let mut out: Vec<usize> = Vec::new();
    let gap = (reach.ceil() as usize).max(2);
    for i in order {
        let far = |j: &usize| {
            let d = i.abs_diff(*j);
            if closed {
                d.min(n - d) > gap
            } else {
                d > gap
            }
        };
        if out.iter().all(far) {
            out.push(i);
        }
    }
    out.sort_unstable();
    out
}

/// Schodki pikseli wygładzone średnią 1-2-1; narożniki i końce zostają.
fn smoothed(pts: &[Point], closed: bool, corners: &[usize]) -> Vec<Point> {
    let n = pts.len();
    let mut fixed = vec![false; n];
    for &c in corners {
        for d in [n - 1, 0, 1] {
            fixed[(c + d) % n] = true;
        }
    }
    if !closed {
        (fixed[0], fixed[n - 1]) = (true, true);
    }
    let mut p = pts.to_vec();
    if n < 8 {
        return p;
    }
    for _ in 0..3 {
        let q = p.clone();
        for i in 0..n {
            if !fixed[i] {
                let (a, b) = (q[(i + n - 1) % n], q[(i + 1) % n]);
                p[i] = ((a.to_vec2() + b.to_vec2()) * 0.25 + q[i].to_vec2() * 0.5).to_point();
            }
        }
    }
    p
}

/// Ostry narożnik: przecięcie prostych poprowadzonych przez punkty po obu stronach.
fn sharp(pts: &[Point], closed: bool, i: usize) -> Point {
    let side = |dir: isize| {
        let a = walk(pts, closed, i, dir, 1.4);
        let b = walk(pts, closed, i, dir, 1.4 + REACH);
        (pts[a], pts[b] - pts[a])
    };
    let ((a, u), (b, v)) = (side(-1), side(1));
    let c = u.cross(v);
    if u.hypot() < 1.0 || v.hypot() < 1.0 || c.abs() < 0.2 * u.hypot() * v.hypot() {
        return pts[i];
    }
    let q = a + u * ((b - a).cross(v) / c);
    if q.distance(pts[i]) < 1.5 {
        q
    } else {
        pts[i]
    }
}

fn bez(c: &[Point; 4], t: f64) -> Point {
    let s = 1.0 - t;
    let p = |i: usize| c[i].to_vec2();
    (p(0) * (s * s * s) + p(1) * (3.0 * s * s * t) + p(2) * (3.0 * s * t * t) + p(3) * (t * t * t))
        .to_point()
}

/// Krzywe od pierwszego do ostatniego punktu; `t1`, `t2` to kierunki do środka fragmentu.
fn cubic(p: &[Point], t1: Vec2, t2: Vec2, tol: f64, depth: u32, out: &mut BezPath) -> usize {
    let n = p.len();
    let (a, b) = (p[0], p[n - 1]);
    if n == 2 || depth > 40 {
        out.line_to(b);
        return 1;
    }
    // parametr proporcjonalny do długości łamanej
    let mut u = vec![0.0];
    for w in p.windows(2) {
        u.push(u[u.len() - 1] + w[0].distance(w[1]));
    }
    let total = u[n - 1].max(1e-12);
    u.iter_mut().for_each(|v| *v /= total);
    let mut worst = (0.0, n / 2);
    for _ in 0..6 {
        let c = solve(p, &u, t1, t2);
        worst = (0.0, n / 2);
        for i in 1..n - 1 {
            let d = bez(&c, u[i]).distance(p[i]);
            if d > worst.0 {
                worst = (d, i);
            }
        }
        if worst.0 <= tol {
            out.curve_to(c[1], c[2], b);
            return 1;
        }
        if worst.0 > 4.0 * tol + 2.0 {
            break;
        }
        // poprawa parametrów metodą Newtona
        for i in 1..n - 1 {
            u[i] = newton(&c, p[i], u[i]);
        }
        if u.windows(2).any(|w| w[1] < w[0]) {
            break;
        }
    }
    let i = worst.1.clamp(1, n - 2);
    let (l, r) = (i.saturating_sub(4), (i + 4).min(n - 1));
    let mid = p[r] - p[l];
    let mid = if mid.hypot() > 1e-9 {
        mid.normalize()
    } else {
        (b - a) / (b - a).hypot().max(1e-9)
    };
    cubic(&p[..=i], t1, -mid, tol, depth + 1, out) + cubic(&p[i..], mid, t2, tol, depth + 1, out)
}

fn solve(p: &[Point], u: &[f64], t1: Vec2, t2: Vec2) -> [Point; 4] {
    let (a, b) = (p[0], p[p.len() - 1]);
    let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (q, &t) in p.iter().zip(u) {
        let s = 1.0 - t;
        let (b1, b2) = (3.0 * s * s * t, 3.0 * s * t * t);
        let (v1, v2) = (t1 * b1, t2 * b2);
        let base = a.to_vec2() * (s * s * s + b1) + b.to_vec2() * (b2 + t * t * t);
        let d = q.to_vec2() - base;
        c00 += v1.dot(v1);
        c01 += v1.dot(v2);
        c11 += v2.dot(v2);
        x0 += v1.dot(d);
        x1 += v2.dot(d);
    }
    let det = c00 * c11 - c01 * c01;
    let chord = a.distance(b);
    let third = chord / 3.0;
    let (mut l, mut r) = if det.abs() > 1e-12 {
        ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det)
    } else {
        (third, third)
    };
    // ujemne albo zerowe uchwyty dawałyby pętlę
    let min = 1e-3 * chord.max(1e-3);
    if l < min || r < min || !l.is_finite() || !r.is_finite() {
        (l, r) = (third, third);
    }
    [a, a + t1 * l, b + t2 * r, b]
}

fn newton(c: &[Point; 4], q: Point, t: f64) -> f64 {
    let d1 = [0, 1, 2].map(|i| (c[i + 1] - c[i]) * 3.0);
    let d2 = [0, 1].map(|i| (d1[i + 1] - d1[i]) * 2.0);
    let s = 1.0 - t;
    let p = bez(c, t) - q;
    let v = d1[0] * (s * s) + d1[1] * (2.0 * s * t) + d1[2] * (t * t);
    let w = d2[0] * s + d2[1] * t;
    let den = v.dot(v) + p.dot(w);
    if den.abs() < 1e-12 {
        t
    } else {
        (t - p.dot(v) / den).clamp(0.0, 1.0)
    }
}
