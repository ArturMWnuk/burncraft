//! Znaczniki Print & Cut na obrazie stołu: krzyżyki i pełne koła (ADR 0023).
//! Znaczniki z numerem rozpoznaje [`crate::detect::tags`].

use crate::align::Rgba;
use crate::detect::{blobs, bounds, dark_mask, round_blobs, window};
use crate::frame::Gray;
use crate::math::P2;

/// Rozpoznany znacznik bez numeru, w pikselach obrazu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    pub at: P2,
    /// Długość ramion krzyżyka albo średnica koła.
    pub size: f64,
}

/// Obraz w odcieniach szarości; miejsca niewidziane przez kamerę dostają średnią jasność, żeby
/// ich brzeg nie udawał znacznika.
pub fn gray(img: &Rgba) -> Gray {
    let luma =
        |c: &[u8; 4]| (u32::from(c[0]) * 77 + u32::from(c[1]) * 151 + u32::from(c[2]) * 28) >> 8;
    let px = img.data.as_chunks::<4>().0;
    let (sum, n) = px
        .iter()
        .filter(|c| c[3] > 0)
        .fold((0u64, 0u64), |s, c| (s.0 + u64::from(luma(c)), s.1 + 1));
    let mean = sum.checked_div(n).unwrap_or(0) as u8;
    Gray {
        w: img.w as usize,
        h: img.h as usize,
        px: px
            .iter()
            .map(|c| if c[3] > 0 { luma(c) as u8 } else { mean })
            .collect(),
    }
}

/// Krzyżyki i koła na obrazie stołu.
pub fn spots(img: &Rgba) -> Vec<Seen> {
    let g = gray(img);
    let mut out: Vec<Seen> = round_blobs(&g)
        .into_iter()
        // koło, a nie kwadrat ani kreska
        .filter(|(_, size, far)| *far < size / 2.0 * 1.13 + 1.0)
        .map(|(at, size, _)| Seen { at, size })
        .collect();
    let mut mask = dark_mask(&g, window(&g));
    out.extend(
        blobs(&mut mask, g.w, g.h, 12)
            .iter()
            .filter_map(|b| cross(b, &g)),
    );
    // znacznik ucięty brzegiem widzianego obszaru ma fałszywy środek
    out.retain(|s| {
        let r = s.size / 2.0 + 2.0;
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter()
            .all(|(i, j)| {
                let (x, y) = (s.at[0] + i * r, s.at[1] + j * r);
                x >= 0.0
                    && y >= 0.0
                    && x < f64::from(img.w)
                    && y < f64::from(img.h)
                    && img.data[(y as usize * img.w as usize + x as usize) * 4 + 3] > 0
            })
    });
    out
}

/// Czy plama jest krzyżykiem o równych, prostopadłych ramionach.
fn cross(b: &[u32], g: &Gray) -> Option<Seen> {
    let [x0, y0, x1, y1] = bounds(b, g.w);
    let (w, h) = ((x1 - x0 + 1) as f64, (y1 - y0 + 1) as f64);
    if w < 7.0 || h < 7.0 || w > h * 1.4 || h > w * 1.4 || b.len() as f64 > 0.6 * w * h {
        return None;
    }
    let back = f64::from(
        (x0..=x1)
            .flat_map(|x| [g.px[y0 * g.w + x], g.px[y1 * g.w + x]])
            .max()?,
    );
    // piksele z wagą: im ciemniejszy, tym większa część punktu to linia
    let p: Vec<(f64, f64, f64)> = b
        .iter()
        .map(|i| {
            let i = *i as usize;
            let k = (back - f64::from(g.px[i])).max(1.0);
            ((i % g.w) as f64 + 0.5, (i / g.w) as f64 + 0.5, k)
        })
        .collect();
    let sum: f64 = p.iter().map(|p| p.2).sum();
    let mx = p.iter().map(|p| p.0 * p.2).sum::<f64>() / sum;
    let my = p.iter().map(|p| p.1 * p.2).sum::<f64>() / sum;
    // momenty kątowe: krzyżyk powtarza się co 90°, odcinek co 180°
    let (mut c2, mut s2, mut c4, mut s4, mut rs) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (x, y, k) in &p {
        let (dx, dy) = (x - mx, y - my);
        let r = dx.hypot(dy) * k;
        let a = dy.atan2(dx);
        c2 += r * (2.0 * a).cos();
        s2 += r * (2.0 * a).sin();
        c4 += r * (4.0 * a).cos();
        s4 += r * (4.0 * a).sin();
        rs += r;
    }
    if c2.hypot(s2) > 0.25 * rs || c4.hypot(s4) < 0.7 * rs {
        return None;
    }
    let a = s4.atan2(c4) / 4.0;
    let line = |a: f64| {
        let (u, v) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
        let mut n = [0.0f64; 5];
        let (mut lo, mut hi) = (0.0f64, 0.0f64);
        for (x, y, k) in &p {
            let (dx, dy) = (x - mx, y - my);
            let (s, t) = (dx * u[0] + dy * u[1], dx * v[0] + dy * v[1]);
            if t.abs() > s.abs() * 0.5 {
                continue;
            }
            for (q, e) in n.iter_mut().zip([1.0, s, t, s * s, s * t]) {
                *q += k * e;
            }
            (lo, hi) = (lo.min(s), hi.max(s));
        }
        // ramiona po obu stronach środka, podobnej długości
        if n[0] <= 0.0 || -lo < hi * 0.7 || hi < -lo * 0.7 {
            return None;
        }
        let d = n[0] * n[3] - n[1] * n[1];
        if d.abs() < 1e-9 {
            return None;
        }
        // t = p·s + q
        let slope = (n[0] * n[4] - n[1] * n[2]) / d;
        let shift = (n[2] - slope * n[1]) / n[0];
        Some((
            [mx + v[0] * shift, my + v[1] * shift],
            [u[0] + v[0] * slope, u[1] + v[1] * slope],
            hi - lo,
        ))
    };
    let (p1, d1, l1) = line(a)?;
    let (p2, d2, l2) = line(a + std::f64::consts::FRAC_PI_2)?;
    if l1 < l2 * 0.75 || l2 < l1 * 0.75 {
        return None;
    }
    let det = d1[0] * d2[1] - d1[1] * d2[0];
    if det.abs() < 0.9 * d1[0].hypot(d1[1]) * d2[0].hypot(d2[1]) {
        return None;
    }
    let t = ((p2[0] - p1[0]) * d2[1] - (p2[1] - p1[1]) * d2[0]) / det;
    Some(Seen {
        at: [p1[0] + d1[0] * t, p1[1] + d1[1] * t],
        size: (l1 + l2) / 2.0,
    })
}
