//! Dopasowanie projektu do zmierzonych punktów (Print & Cut): obrót i przesunięcie, skala,
//! pełna transformacja afiniczna oraz kojarzenie znaczników bez numerów.

use kurbo::{Affine, Point, Vec2};

/// Co wolno zmienić, żeby projekt trafił w znaczniki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// Obrót i przesunięcie.
    Rigid,
    /// Obrót, przesunięcie i jedna skala.
    Similarity,
    /// Także różne skale osi i skos.
    Affine,
}

impl Model {
    pub fn min_points(self) -> usize {
        match self {
            Model::Rigid | Model::Similarity => 2,
            Model::Affine => 3,
        }
    }

    /// Czy przy tylu punktach zostaje błąd, który można zmierzyć.
    pub fn measures(self, points: usize) -> bool {
        match self {
            Model::Rigid => points >= 2,
            Model::Similarity => points >= 3,
            Model::Affine => points >= 4,
        }
    }
}

/// Transformacja najmniejszych kwadratów z par (projekt, pomiar). `None`: za mało punktów albo
/// punkty nie wyznaczają wyniku (powtórzone, na jednej prostej, odbicie lustrzane).
pub fn fit(pairs: &[(Point, Point)], model: Model) -> Option<Affine> {
    let n = pairs.len();
    if n < model.min_points()
        || pairs
            .iter()
            .any(|(a, b)| ![a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()))
    {
        return None;
    }
    let mean = |f: fn(&(Point, Point)) -> Point| {
        pairs.iter().map(|p| f(p).to_vec2()).sum::<Vec2>() / n as f64
    };
    let (ma, mb) = (mean(|p| p.0), mean(|p| p.1));
    // sumy iloczynów współrzędnych względem środków
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    let (mut ux, mut uy, mut vx, mut vy) = (0.0, 0.0, 0.0, 0.0);
    for (a, b) in pairs {
        let (p, q) = (a.to_vec2() - ma, b.to_vec2() - mb);
        xx += p.x * p.x;
        xy += p.x * p.y;
        yy += p.y * p.y;
        ux += p.x * q.x;
        uy += p.y * q.x;
        vx += p.x * q.y;
        vy += p.y * q.y;
    }
    let spread = xx + yy;
    if spread < 1e-6 {
        return None;
    }
    let [a, b, c, d] = match model {
        Model::Affine => {
            let det = xx * yy - xy * xy;
            if det < 1e-4 * spread * spread {
                return None;
            }
            [
                (ux * yy - uy * xy) / det,
                (vx * yy - vy * xy) / det,
                (uy * xx - ux * xy) / det,
                (vy * xx - vx * xy) / det,
            ]
        }
        _ => {
            let (dot, cross) = (ux + vy, vx - uy);
            let l = dot.hypot(cross);
            if l < 1e-6 {
                return None;
            }
            let k = if model == Model::Rigid {
                1.0
            } else {
                l / spread
            };
            let (cos, sin) = (dot / l * k, cross / l * k);
            [cos, sin, -sin, cos]
        }
    };
    if a * d - b * c <= 1e-9 {
        return None;
    }
    let m = Affine::new([a, b, c, d, 0.0, 0.0]);
    let t = mb - (m * ma.to_point()).to_vec2();
    Some(Affine::translate(t) * m)
}

/// Odległości punktów po transformacji od pomiarów.
pub fn errors(m: Affine, pairs: &[(Point, Point)]) -> Vec<f64> {
    pairs.iter().map(|(a, b)| (m * *a).distance(*b)).collect()
}

/// Składniki transformacji w postaci zrozumiałej dla człowieka.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parts {
    /// Obrót osi x, stopnie (−180, 180].
    pub rotation: f64,
    pub scale: [f64; 2],
    /// O ile kąt między osiami różni się od prostego, stopnie.
    pub skew: f64,
    pub shift: [f64; 2],
}

pub fn parts(m: Affine) -> Parts {
    let [a, b, c, d, e, f] = m.as_coeffs();
    let sx = a.hypot(b);
    let det = a * d - b * c;
    Parts {
        rotation: b.atan2(a).to_degrees(),
        scale: [sx, if sx > 0.0 { det / sx } else { 0.0 }],
        skew: (a * c + b * d).atan2(det).to_degrees(),
        shift: [e, f],
    }
}

/// Znacznik bez numeru: środek i rozmiar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: Point,
    pub size: f64,
}

/// Skojarzenie znaczników projektu z widzianymi.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    /// Dla każdego znacznika projektu: który widziany; `None` = nieznaleziony.
    pub found: Vec<Option<usize>>,
    /// Inne ułożenie pasuje tak samo dobrze; wybrano najmniejszy obrót.
    pub ambiguous: bool,
}

/// Szuka ułożenia projektu, w którym znaczniki trafiają w widziane. Skala i skos mogą odbiegać
/// najwyżej o kilka procent. Najwięcej trafień wygrywa; przy remisie najmniejszy obrót, a potem
/// najmniejsze przesunięcie.
pub fn match_spots(design: &[Spot], seen: &[Spot]) -> Option<Match> {
    const STRETCH: f64 = 0.04;
    struct Try {
        found: Vec<Option<usize>>,
        hits: usize,
        rms: f64,
        turn: f64,
        shift: f64,
    }
    let need = design.len().saturating_sub(1).max(2);
    if design.len() < 2 {
        return None;
    }
    let sized = |a: f64, b: f64| b > a * 0.7 && b < a * 1.4;
    let mut tries: Vec<Try> = Vec::new();
    for i in 0..design.len() {
        for j in i + 1..design.len() {
            let (a, b) = (design[i], design[j]);
            let l = a.at.distance(b.at);
            if l < 1.0 {
                continue;
            }
            for (p, sp) in seen.iter().enumerate() {
                if !sized(a.size, sp.size) {
                    continue;
                }
                for (q, sq) in seen.iter().enumerate() {
                    let k = sp.at.distance(sq.at) / l;
                    if p == q || !sized(b.size, sq.size) || (k - 1.0).abs() > STRETCH {
                        continue;
                    }
                    let Some(m) = fit(&[(a.at, sp.at), (b.at, sq.at)], Model::Rigid) else {
                        continue;
                    };
                    let mut used = vec![false; seen.len()];
                    (used[p], used[q]) = (true, true);
                    let mut found = vec![None; design.len()];
                    (found[i], found[j]) = (Some(p), Some(q));
                    for (n, d) in design.iter().enumerate() {
                        if found[n].is_some() {
                            continue;
                        }
                        let at = m * d.at;
                        let reach = 1.0 + a.at.distance(d.at).max(b.at.distance(d.at)) * STRETCH;
                        let best = seen
                            .iter()
                            .enumerate()
                            .filter(|(k, s)| !used[*k] && sized(d.size, s.size))
                            .map(|(k, s)| (k, s.at.distance(at)))
                            .filter(|(_, e)| *e <= reach)
                            .min_by(|x, y| x.1.total_cmp(&y.1));
                        if let Some((k, _)) = best {
                            used[k] = true;
                            found[n] = Some(k);
                        }
                    }
                    let hits = found.iter().flatten().count();
                    if hits < need || tries.iter().any(|t| t.found == found) {
                        continue;
                    }
                    let pairs: Vec<_> = found
                        .iter()
                        .zip(design)
                        .filter_map(|(f, d)| f.map(|f| (d.at, seen[f].at)))
                        .collect();
                    let Some(m) = fit(&pairs, Model::Rigid) else {
                        continue;
                    };
                    let e = errors(m, &pairs);
                    let mid =
                        pairs.iter().map(|p| p.0.to_vec2()).sum::<Vec2>() / pairs.len() as f64;
                    tries.push(Try {
                        hits,
                        rms: (e.iter().map(|v| v * v).sum::<f64>() / e.len() as f64).sqrt(),
                        turn: parts(m).rotation.abs(),
                        shift: (m * mid.to_point()).distance(mid.to_point()),
                        found,
                    });
                }
            }
        }
    }
    let hits = tries.iter().map(|t| t.hits).max()?;
    let rms = tries
        .iter()
        .filter(|t| t.hits == hits)
        .map(|t| t.rms)
        .fold(f64::MAX, f64::min);
    tries.retain(|t| t.hits == hits && t.rms <= rms * 1.5 + 0.5);
    let ambiguous = tries.len() > 1;
    let best = tries.into_iter().min_by(|a, b| {
        // obroty różniące się o mniej niż pół stopnia to ten sam obrót
        let r = |t: &Try| (t.turn * 2.0).round();
        r(a).total_cmp(&r(b)).then(a.shift.total_cmp(&b.shift))
    })?;
    Some(Match {
        found: best.found,
        ambiguous,
    })
}
