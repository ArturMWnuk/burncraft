//! Model obiektywu i kalibracja z kilku zdjęć wzorca (ADR 0022 §3).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::math::{homography, plane_pose, rotation, rotation_vector, step, P2, P3};
use crate::CameraError;

/// Najmniejsza liczba zdjęć wzorca.
pub const MIN_VIEWS: usize = 3;
pub const MAX_VIEWS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LensModel {
    /// Zwykły obiektyw: zniekształcenie promieniowe k1, k2 i styczne p1, p2 (Brown–Conrady).
    Standard,
    /// Obiektyw szerokokątny („rybie oko”): kąt padania z k1…k4 (Kannala–Brandt).
    Fisheye,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Grade {
    Good,
    Fair,
    Poor,
}

/// Wynik jakości kalibracji (REQ-12-014).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Quality {
    /// Ocena z błędu, pokrycia kadru i pochylenia wzorca.
    pub grade: Grade,
    /// Średni błąd odwzorowania punktów wzorca, piksele.
    pub rms: f64,
    /// Największy błąd, piksele.
    pub max: f64,
    /// Część kadru, w której były punkty wzorca (0–1).
    pub coverage: f64,
    /// Największy kąt między płaszczyznami wzorca na zdjęciach, stopnie.
    pub tilt: f64,
    pub views: usize,
    pub points: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lens {
    pub model: LensModel,
    /// Rozdzielczość obrazu, dla której policzono kalibrację.
    pub size: [u32; 2],
    /// Ogniskowe w pikselach.
    pub f: P2,
    /// Środek optyczny w pikselach.
    pub c: P2,
    /// Współczynniki zniekształcenia (kolejność zależy od modelu).
    pub k: [f64; 4],
    #[serde(default)]
    pub quality: Option<Quality>,
}

/// Punkty jednego zdjęcia: położenie na wzorcu (mm) i na obrazie (piksele).
pub type View = Vec<(P2, P2)>;

impl Lens {
    /// Obiektyw bez zniekształceń — dla kamery bez kalibracji.
    pub fn plain(size: [u32; 2]) -> Lens {
        let [w, h] = size.map(f64::from);
        Lens {
            model: LensModel::Standard,
            size,
            f: [w, w],
            c: [w / 2.0, h / 2.0],
            k: [0.0; 4],
            quality: None,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let ok = self.f.iter().all(|v| *v > 0.0 && v.is_finite())
            && self.c.iter().chain(&self.k).all(|v| v.is_finite())
            && self.size.iter().all(|v| (1..=20_000).contains(v));
        ok.then_some(()).ok_or_else(|| "lens: złe parametry".into())
    }

    /// Ta sama kalibracja dla innej rozdzielczości o tych samych proporcjach.
    pub fn scaled(&self, size: [u32; 2]) -> Option<Lens> {
        if size == self.size {
            return Some(self.clone());
        }
        let s: P2 = std::array::from_fn(|i| f64::from(size[i]) / f64::from(self.size[i]));
        if (s[0] / s[1] - 1.0).abs() > 0.01 {
            return None;
        }
        Some(Lens {
            size,
            f: [self.f[0] * s[0], self.f[1] * s[1]],
            c: [self.c[0] * s[0], self.c[1] * s[1]],
            ..self.clone()
        })
    }

    /// Kierunek (układ znormalizowany, z = 1) → piksel.
    pub fn project(&self, p: P2) -> P2 {
        let [x, y] = p;
        let r2 = x * x + y * y;
        let [k1, k2, k3, k4] = self.k;
        let [u, v] = match self.model {
            LensModel::Standard => {
                let d = 1.0 + r2 * (k1 + r2 * k2);
                [
                    x * d + 2.0 * k3 * x * y + k4 * (r2 + 2.0 * x * x),
                    y * d + k3 * (r2 + 2.0 * y * y) + 2.0 * k4 * x * y,
                ]
            }
            LensModel::Fisheye => {
                let r = r2.sqrt();
                let s = if r < 1e-9 {
                    1.0
                } else {
                    self.bend(r.atan()) / r
                };
                [x * s, y * s]
            }
        };
        [u * self.f[0] + self.c[0], v * self.f[1] + self.c[1]]
    }

    fn bend(&self, t: f64) -> f64 {
        let [k1, k2, k3, k4] = self.k;
        let q = t * t;
        t * (1.0 + q * (k1 + q * (k2 + q * (k3 + q * k4))))
    }

    /// Piksel → kierunek; `None`, gdy piksel leży poza zakresem modelu.
    pub fn unproject(&self, p: P2) -> Option<P2> {
        let d = [
            (p[0] - self.c[0]) / self.f[0],
            (p[1] - self.c[1]) / self.f[1],
        ];
        if self.model == LensModel::Fisheye {
            let r = d[0].hypot(d[1]);
            if r < 1e-12 {
                return Some(d);
            }
            // funkcja kąta jest rosnąca w zakresie obiektywu: połowienie jest pewne
            let (mut lo, mut hi) = (0.0, self.limit().atan());
            if self.bend(hi) < r {
                return None;
            }
            for _ in 0..60 {
                let m = (lo + hi) / 2.0;
                if self.bend(m) < r {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            let s = lo.tan() / r;
            return Some([d[0] * s, d[1] * s]);
        }
        let mut q = d;
        for _ in 0..30 {
            let e = self.project(q);
            let (ex, ey) = (p[0] - e[0], p[1] - e[1]);
            if ex.hypot(ey) < 1e-9 {
                break;
            }
            let h = 1e-6;
            let (a, b) = (
                self.project([q[0] + h, q[1]]),
                self.project([q[0], q[1] + h]),
            );
            let j = [
                (a[0] - e[0]) / h,
                (b[0] - e[0]) / h,
                (a[1] - e[1]) / h,
                (b[1] - e[1]) / h,
            ];
            let det = j[0] * j[3] - j[1] * j[2];
            if det.abs() < 1e-9 {
                return None;
            }
            q[0] += (j[3] * ex - j[1] * ey) / det;
            q[1] += (j[0] * ey - j[2] * ex) / det;
        }
        let e = self.project(q);
        let ok = (e[0] - p[0]).hypot(e[1] - p[1]) < 1e-3 && q[0].hypot(q[1]) <= self.limit();
        ok.then_some(q)
    }

    /// Największy promień (układ znormalizowany), do którego model rośnie. Dalej obraz
    /// zawijałby się z powrotem do środka kadru.
    pub fn limit(&self) -> f64 {
        const FAR: f64 = 50.0;
        let grows = |r: f64| match self.model {
            LensModel::Standard => {
                let q = r * r;
                1.0 + 3.0 * self.k[0] * q + 5.0 * self.k[1] * q * q > 0.0
            }
            LensModel::Fisheye => {
                let q = r.atan().powi(2);
                let [k1, k2, k3, k4] = self.k;
                1.0 + q * (3.0 * k1 + q * (5.0 * k2 + q * (7.0 * k3 + q * 9.0 * k4))) > 0.0
            }
        };
        let mut r = 0.0;
        while r < FAR {
            let next = r + 0.01 + r * 0.02;
            if !grows(next) {
                return r;
            }
            r = next;
        }
        FAR
    }
}

/// Punkt wzorca (mm) w układzie kamery.
fn place(r: &crate::math::M3, t: P3, p: P2) -> P3 {
    std::array::from_fn(|i| r[i * 3] * p[0] + r[i * 3 + 1] * p[1] + t[i])
}

const NI: usize = 8;

fn unpack(model: LensModel, size: [u32; 2], p: &[f64]) -> Lens {
    Lens {
        model,
        size,
        f: [p[0], p[1]],
        c: [p[2], p[3]],
        k: [p[4], p[5], p[6], p[7]],
        quality: None,
    }
}

fn residuals(lens: &Lens, pose: &[f64], view: &View, out: &mut Vec<f64>) -> Option<()> {
    let r = rotation([pose[0], pose[1], pose[2]]);
    let t = [pose[3], pose[4], pose[5]];
    for (a, b) in view {
        let q = place(&r, t, *a);
        if q[2] <= 1e-9 {
            return None;
        }
        let e = lens.project([q[0] / q[2], q[1] / q[2]]);
        out.extend([e[0] - b[0], e[1] - b[1]]);
    }
    Some(())
}

/// Położenie wzorca przy danym obiektywie.
fn pose_of(lens: &Lens, view: &View) -> Option<[f64; 6]> {
    let pairs: Vec<(P2, P2)> = view
        .iter()
        .filter_map(|(a, b)| Some((*a, lens.unproject(*b)?)))
        .collect();
    let (r, t) = plane_pose(&homography(&pairs)?)?;
    let v = rotation_vector(&r);
    Some([v[0], v[1], v[2], t[0], t[1], t[2]])
}

struct Solved {
    lens: Lens,
    params: Vec<f64>,
    cost: f64,
}

fn solve_model(model: LensModel, size: [u32; 2], views: &[View]) -> Option<Solved> {
    let [w, h] = size.map(f64::from);
    // start: kilka ogniskowych, bez zniekształceń
    let mut starts: Vec<(Vec<f64>, f64)> = Vec::new();
    for f in [0.3, 0.4, 0.55, 0.75, 1.0, 1.4, 2.0, 3.0] {
        let mut p = vec![f * w, f * w, w / 2.0, h / 2.0, 0.0, 0.0, 0.0, 0.0];
        let lens = unpack(model, size, &p);
        let mut r = Vec::new();
        let ok = views.iter().all(|v| {
            pose_of(&lens, v).is_some_and(|pose| {
                p.extend(pose);
                residuals(&lens, &pose, v, &mut r).is_some()
            })
        });
        if ok {
            starts.push((p, r.iter().map(|v| v * v).sum()));
        }
    }
    starts.sort_by(|a, b| a.1.total_cmp(&b.1));
    starts.truncate(3);
    starts
        .into_iter()
        .filter_map(|(p, _)| refine(model, size, views, p))
        .min_by(|a, b| a.cost.total_cmp(&b.cost))
}

/// LM: pochodne położeń są niezerowe tylko dla własnego zdjęcia.
fn refine(model: LensModel, size: [u32; 2], views: &[View], mut p: Vec<f64>) -> Option<Solved> {
    let n = p.len();
    let all = |p: &[f64]| -> Option<Vec<f64>> {
        if p[0] <= 1.0 || p[1] <= 1.0 {
            return None;
        }
        let lens = unpack(model, size, p);
        let mut out = Vec::new();
        for (i, v) in views.iter().enumerate() {
            residuals(&lens, &p[NI + i * 6..NI + i * 6 + 6], v, &mut out)?;
        }
        Some(out)
    };
    let mut r = all(&p)?;
    let mut cost: f64 = r.iter().map(|v| v * v).sum();
    let mut lambda = 1e-3;
    for _ in 0..100 {
        let (mut a, mut g) = (vec![0.0; n * n], vec![0.0; n]);
        let mut at = 0;
        for (i, v) in views.iter().enumerate() {
            let base = NI + i * 6;
            let index: Vec<usize> = (0..NI).chain(base..base + 6).collect();
            let r0 = &r[at..at + v.len() * 2];
            at += v.len() * 2;
            let mut j = Vec::with_capacity(index.len());
            for &k in &index {
                let d = 1e-6 * p[k].abs().max(1e-2);
                let mut q = p.clone();
                q[k] += d;
                let mut r1 = Vec::with_capacity(r0.len());
                residuals(&unpack(model, size, &q), &q[base..base + 6], v, &mut r1)?;
                j.push(
                    r1.iter()
                        .zip(r0)
                        .map(|(x, y)| (x - y) / d)
                        .collect::<Vec<f64>>(),
                );
            }
            for (x, &ix) in index.iter().enumerate() {
                for (y, &iy) in index.iter().enumerate() {
                    a[ix * n + iy] += j[x].iter().zip(&j[y]).map(|(s, t)| s * t).sum::<f64>();
                }
                g[ix] -= j[x].iter().zip(r0).map(|(s, t)| s * t).sum::<f64>();
            }
        }
        let before = cost;
        if !step(&mut p, &mut r, &mut cost, &mut lambda, &a, &g, &all)
            || before - cost < before * 1e-10
        {
            break;
        }
    }
    Some(Solved {
        lens: unpack(model, size, &p),
        params: p,
        cost,
    })
}

fn quality(s: &Solved, views: &[View]) -> Quality {
    let mut r = Vec::new();
    for (i, v) in views.iter().enumerate() {
        let _ = residuals(&s.lens, &s.params[NI + i * 6..NI + i * 6 + 6], v, &mut r);
    }
    let e: Vec<f64> = r
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| c[0].hypot(c[1]))
        .collect();
    let points = e.len();
    let rms = (e.iter().map(|v| v * v).sum::<f64>() / points.max(1) as f64).sqrt();
    let max = e.iter().copied().fold(0.0, f64::max);
    // pokrycie: siatka 8 × 6
    let [w, h] = s.lens.size.map(f64::from);
    let mut cells = [false; 48];
    for (_, b) in views.iter().flatten() {
        let x = (b[0] / w * 8.0).clamp(0.0, 7.0) as usize;
        let y = (b[1] / h * 6.0).clamp(0.0, 5.0) as usize;
        cells[y * 8 + x] = true;
    }
    let coverage = cells.iter().filter(|c| **c).count() as f64 / 48.0;
    let normals: Vec<P3> = (0..views.len())
        .map(|i| {
            let q = &s.params[NI + i * 6..];
            let m = rotation([q[0], q[1], q[2]]);
            [m[2], m[5], m[8]]
        })
        .collect();
    let mut tilt = 0.0f64;
    for (i, a) in normals.iter().enumerate() {
        for b in &normals[i + 1..] {
            let d = a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
            tilt = tilt.max(d.clamp(-1.0, 1.0).acos().to_degrees());
        }
    }
    // próg w pikselach rośnie z rozdzielczością
    let unit = (w.max(h) / 1280.0).max(1.0);
    let grade = if rms > 1.5 * unit || coverage < 0.3 || tilt < 5.0 {
        Grade::Poor
    } else if rms <= 0.5 * unit && coverage >= 0.5 && tilt >= 15.0 {
        Grade::Good
    } else {
        Grade::Fair
    };
    Quality {
        grade,
        rms,
        max,
        coverage,
        tilt,
        views: views.len(),
        points,
    }
}

/// Kalibruje obiektyw. `model: None` = lepszy z dwóch modeli.
pub fn calibrate(
    views: &[View],
    size: [u32; 2],
    model: Option<LensModel>,
) -> Result<Lens, CameraError> {
    if views.len() < MIN_VIEWS {
        return Err(CameraError::Invalid(format!(
            "kalibracja potrzebuje co najmniej {MIN_VIEWS} zdjęć wzorca, a jest {}",
            views.len()
        )));
    }
    if views.iter().any(|v| v.len() < 6) {
        return Err(CameraError::Invalid(
            "na każdym zdjęciu musi być co najmniej 6 punktów wzorca".into(),
        ));
    }
    let run = |m| solve_model(m, size, views);
    let best = match model {
        Some(m) => run(m),
        None => match (run(LensModel::Standard), run(LensModel::Fisheye)) {
            // przy podobnym błędzie prostszy opis zwykłego obiektywu
            (Some(s), Some(f)) => Some(if f.cost < s.cost * 0.6 { f } else { s }),
            (s, f) => s.or(f),
        },
    }
    .ok_or_else(|| {
        CameraError::Invalid(
            "nie udało się policzyć kalibracji — zrób zdjęcia wzorca pod różnymi kątami".into(),
        )
    })?;
    let q = quality(&best, views);
    let mut lens = best.lens;
    lens.quality = Some(q);
    lens.validate().map_err(CameraError::Invalid)?;
    Ok(lens)
}
