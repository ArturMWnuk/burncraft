//! Małe układy równań, homografia i dopasowanie najmniejszych kwadratów.

pub type P2 = [f64; 2];
pub type P3 = [f64; 3];
/// Macierz 3 × 3 wierszami.
pub type M3 = [f64; 9];

/// Rozwiązuje `a x = b` (n × n wierszami) eliminacją z wyborem elementu głównego.
pub fn solve(mut a: Vec<f64>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    let scale = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if scale == 0.0 || !scale.is_finite() {
        return None;
    }
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i * n + c].abs().total_cmp(&a[j * n + c].abs()))?;
        if a[p * n + c].abs() < scale * 1e-14 {
            return None;
        }
        if p != c {
            for k in 0..n {
                a.swap(p * n + k, c * n + k);
            }
            b.swap(p, c);
        }
        for r in c + 1..n {
            let f = a[r * n + c] / a[c * n + c];
            if f == 0.0 {
                continue;
            }
            for k in c..n {
                a[r * n + k] -= f * a[c * n + k];
            }
            b[r] -= f * b[c];
        }
    }
    for c in (0..n).rev() {
        for k in c + 1..n {
            b[c] -= a[c * n + k] * b[k];
        }
        b[c] /= a[c * n + c];
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}

pub fn mul(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|i| (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum())
}

pub fn inverse(m: &M3) -> Option<M3> {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    let size = m.iter().fold(0.0f64, |s, v| s.max(v.abs()));
    if !det.is_finite() || det.abs() <= size.powi(3) * 1e-15 {
        return None;
    }
    Some(
        [
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ]
        .map(|v| v / det),
    )
}

/// Punkt po homografii; `None` = za płaszczyzną obrazu.
pub fn apply(h: &M3, p: P2) -> Option<P2> {
    let w = h[6] * p[0] + h[7] * p[1] + h[8];
    if w.abs() < 1e-12 {
        return None;
    }
    let r = [
        (h[0] * p[0] + h[1] * p[1] + h[2]) / w,
        (h[3] * p[0] + h[4] * p[1] + h[5]) / w,
    ];
    r.iter().all(|v| v.is_finite()).then_some(r)
}

/// Przesunięcie do środka ciężkości i skala, która daje średnią odległość √2.
fn normalizer(p: impl Iterator<Item = P2> + Clone) -> Option<M3> {
    let n = p.clone().count() as f64;
    let (sx, sy) = p.clone().fold((0.0, 0.0), |s, q| (s.0 + q[0], s.1 + q[1]));
    let (mx, my) = (sx / n, sy / n);
    let d = p.map(|q| (q[0] - mx).hypot(q[1] - my)).sum::<f64>() / n;
    if !(d > 1e-12 && d.is_finite()) {
        return None;
    }
    let s = std::f64::consts::SQRT_2 / d;
    Some([s, 0.0, -s * mx, 0.0, s, -s * my, 0.0, 0.0, 1.0])
}

/// Homografia `from` → `to` z co najmniej czterech par; `None` = punkty współliniowe.
pub fn homography(pairs: &[(P2, P2)]) -> Option<M3> {
    if pairs.len() < 4 {
        return None;
    }
    let t0 = normalizer(pairs.iter().map(|p| p.0))?;
    let t1 = normalizer(pairs.iter().map(|p| p.1))?;
    let (mut a, mut b) = (vec![0.0; 64], vec![0.0; 8]);
    for (p, q) in pairs {
        let ([x, y], [u, v]) = (apply(&t0, *p)?, apply(&t1, *q)?);
        for (row, rhs) in [
            ([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y], u),
            ([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y], v),
        ] {
            for i in 0..8 {
                for j in 0..8 {
                    a[i * 8 + j] += row[i] * row[j];
                }
                b[i] += row[i] * rhs;
            }
        }
    }
    let h = solve(a, b)?;
    let h: M3 = std::array::from_fn(|i| if i < 8 { h[i] } else { 1.0 });
    let r = mul(&mul(&inverse(&t1)?, &h), &t0);
    // trzy punkty na prostej dają macierz osobliwą albo bliską osobliwej
    let n = mul(&mul(&t1, &r), &inverse(&t0)?);
    let [a, b, c, d, e, f, g, h, i] = n;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    (det.abs() > 1e-6 && r.iter().all(|v| v.is_finite())).then_some(r)
}

/// Homografia dopasowana do błędu w układzie docelowym (LM na 8 parametrach).
pub fn homography_fit(pairs: &[(P2, P2)]) -> Option<M3> {
    let h = homography(pairs)?;
    let m = h.iter().fold(0.0f64, |s, v| s.max(v.abs()));
    let start: Vec<f64> = h.iter().map(|v| v / m).collect();
    let full = |p: &[f64]| -> M3 { std::array::from_fn(|i| p[i]) };
    let (p, _) = minimize(start, 40, |p| {
        let h = full(p);
        let mut r = Vec::with_capacity(pairs.len() * 2 + 1);
        for (a, b) in pairs {
            let q = apply(&h, *a)?;
            r.extend([q[0] - b[0], q[1] - b[1]]);
        }
        // skala homografii jest dowolna: trzymamy normę
        r.push(p.iter().map(|v| v * v).sum::<f64>().sqrt() - 1.0);
        Some(r)
    })?;
    Some(full(&p))
}

fn cost(r: &[f64]) -> f64 {
    r.iter().map(|v| v * v).sum()
}

/// Levenberg–Marquardt z numeryczną pochodną. Zwraca parametry i sumę kwadratów.
pub fn minimize(
    mut p: Vec<f64>,
    steps: usize,
    f: impl Fn(&[f64]) -> Option<Vec<f64>>,
) -> Option<(Vec<f64>, f64)> {
    let n = p.len();
    let mut r = f(&p)?;
    let mut c = cost(&r);
    let mut lambda = 1e-3;
    for _ in 0..steps {
        let mut j = Vec::with_capacity(n);
        for i in 0..n {
            let d = 1e-6 * p[i].abs().max(1e-3);
            let mut q = p.clone();
            q[i] += d;
            let r1 = f(&q)?;
            j.push(
                r1.iter()
                    .zip(&r)
                    .map(|(a, b)| (a - b) / d)
                    .collect::<Vec<f64>>(),
            );
        }
        let mut a = vec![0.0; n * n];
        let mut g = vec![0.0; n];
        for i in 0..n {
            for k in 0..n {
                a[i * n + k] = j[i].iter().zip(&j[k]).map(|(x, y)| x * y).sum();
            }
            g[i] = -j[i].iter().zip(&r).map(|(x, y)| x * y).sum::<f64>();
        }
        let before = c;
        if !step(&mut p, &mut r, &mut c, &mut lambda, &a, &g, &f) || before - c < before * 1e-12 {
            break;
        }
    }
    Some((p, c))
}

/// Jeden krok LM: zwiększa tłumienie, aż błąd zmaleje. `false` = nie da się poprawić.
#[allow(clippy::too_many_arguments)]
pub fn step(
    p: &mut Vec<f64>,
    r: &mut Vec<f64>,
    c: &mut f64,
    lambda: &mut f64,
    a: &[f64],
    g: &[f64],
    f: &impl Fn(&[f64]) -> Option<Vec<f64>>,
) -> bool {
    let n = g.len();
    for _ in 0..12 {
        let mut m = a.to_vec();
        for i in 0..n {
            m[i * n + i] += *lambda * a[i * n + i].max(1e-12);
        }
        if let Some(d) = solve(m, g.to_vec()) {
            let q: Vec<f64> = p.iter().zip(&d).map(|(x, y)| x + y).collect();
            if let Some(r1) = f(&q) {
                let c1 = cost(&r1);
                if c1.is_finite() && c1 < *c {
                    (*p, *r, *c) = (q, r1, c1);
                    *lambda = (*lambda * 0.2).max(1e-12);
                    return true;
                }
            }
        }
        *lambda *= 6.0;
    }
    false
}

/// Wektor obrotu (oś × kąt) → macierz.
pub fn rotation(r: P3) -> M3 {
    let t = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
    if t < 1e-12 {
        return [1.0, -r[2], r[1], r[2], 1.0, -r[0], -r[1], r[0], 1.0];
    }
    let [x, y, z] = r.map(|v| v / t);
    let (s, c) = t.sin_cos();
    let k = 1.0 - c;
    [
        c + x * x * k,
        x * y * k - z * s,
        x * z * k + y * s,
        y * x * k + z * s,
        c + y * y * k,
        y * z * k - x * s,
        z * x * k - y * s,
        z * y * k + x * s,
        c + z * z * k,
    ]
}

/// Macierz obrotu → wektor obrotu.
pub fn rotation_vector(m: &M3) -> P3 {
    let c = ((m[0] + m[4] + m[8] - 1.0) / 2.0).clamp(-1.0, 1.0);
    let t = c.acos();
    let v = [m[7] - m[5], m[2] - m[6], m[3] - m[1]];
    if t < 1e-9 {
        return v.map(|x| x / 2.0);
    }
    if std::f64::consts::PI - t < 1e-5 {
        // obrót o 180°: oś z największego elementu przekątnej (R = 2nnᵀ − I)
        let d = [m[0], m[4], m[8]];
        let i = (0..3).max_by(|&a, &b| d[a].total_cmp(&d[b])).unwrap_or(0);
        let ni = ((d[i] + 1.0) / 2.0).max(0.0).sqrt();
        let mut n: P3 = std::array::from_fn(|k| (m[i * 3 + k] + m[k * 3 + i]) / (4.0 * ni));
        n[i] = ni;
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        return n.map(|x| x / l * t);
    }
    v.map(|x| x * t / (2.0 * t.sin()))
}

pub fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Położenie płaszczyzny z = 0 względem kamery z homografii płaszczyzna → układ
/// znormalizowany: dwie pierwsze kolumny obrotu i przesunięcie w skali płaszczyzny.
pub fn plane_pose(h: &M3) -> Option<(M3, P3)> {
    let col = |i: usize| [h[i], h[3 + i], h[6 + i]];
    let len = |v: P3| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (a, b, t) = (col(0), col(1), col(2));
    let mut s = (len(a) * len(b)).sqrt();
    if !(s > 1e-15 && s.is_finite()) {
        return None;
    }
    // płaszczyzna jest przed kamerą
    if t[2] < 0.0 {
        s = -s;
    }
    let (mut x, mut y) = (a.map(|v| v / s), b.map(|v| v / s));
    // symetryczna ortogonalizacja: błąd rozkłada się na obie osie
    for _ in 0..8 {
        let e = (x[0] * y[0] + x[1] * y[1] + x[2] * y[2]) / 2.0;
        let (x0, y0) = (x, y);
        x = std::array::from_fn(|i| x0[i] - e * y0[i]);
        y = std::array::from_fn(|i| y0[i] - e * x0[i]);
        let (lx, ly) = (len(x), len(y));
        x = x.map(|v| v / lx);
        y = y.map(|v| v / ly);
    }
    let z = cross(x, y);
    let r = [x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2]];
    r.iter()
        .all(|v| v.is_finite())
        .then_some((r, t.map(|v| v / s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homography_and_pose_round_trip() {
        for rv in [
            [0.2, -0.3, 0.1],
            [2.9, 0.4, -0.5],
            [std::f64::consts::PI, 0.0, 0.0],
        ] {
            let r = rotation(rv);
            let b = rotation(rotation_vector(&r));
            for i in 0..9 {
                assert!((r[i] - b[i]).abs() < 1e-6, "{rv:?}");
            }
            let t = [10.0, -20.0, 400.0];
            let h = [r[0], r[1], t[0], r[3], r[4], t[1], r[6], r[7], t[2]];
            let pts = [
                [0.0, 0.0],
                [90.0, 5.0],
                [100.0, 80.0],
                [-4.0, 70.0],
                [40.0, 33.0],
            ];
            let pairs: Vec<_> = pts.iter().map(|p| (*p, apply(&h, *p).unwrap())).collect();
            let g = homography_fit(&pairs).unwrap();
            let (r1, t1) = plane_pose(&g).unwrap();
            for i in 0..9 {
                assert!((r[i] - r1[i]).abs() < 1e-5, "{rv:?} {r:?} {r1:?}");
            }
            for i in 0..3 {
                assert!((t[i] - t1[i]).abs() < 1e-2, "{t1:?}");
            }
        }
        let line: Vec<_> = (0..6)
            .map(|i| ([i as f64, 2.0 * i as f64], [i as f64, i as f64]))
            .collect();
        assert!(homography(&line).is_none());
    }
}
