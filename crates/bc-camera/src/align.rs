//! Wyrównanie kamery do stołu, obraz stołu w mm i zszywanie kilku kamer (ADR 0022 §4–5).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::Frame;
use crate::lens::Lens;
use crate::math::{apply, homography_fit, inverse, plane_pose, M3, P2};
use crate::CameraError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlignMethod {
    /// Kliknięcia w wypalone punkty.
    Points,
    /// Rozpoznane znaczniki AprilTag albo ArUco.
    Markers,
}

/// Położenie kamery względem stołu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Alignment {
    /// Homografia: stół (mm) → układ znormalizowany obiektywu, wierszami.
    pub h: M3,
    /// Rozdzielczość obrazu podczas wyrównania.
    pub size: [u32; 2],
    pub method: AlignMethod,
    pub points: usize,
    /// Średni błąd w mm; null przy 4 punktach, bo wtedy nie da się go zmierzyć.
    pub rms: Option<f64>,
    /// Największy błąd w mm.
    pub max: Option<f64>,
}

/// Obiektyw kamery albo jego brak (bez korekcji) dla rozdzielczości `size`.
pub fn lens_for(lens: Option<&Lens>, size: [u32; 2]) -> Result<Lens, CameraError> {
    match lens {
        None => Ok(Lens::plain(size)),
        Some(l) => l.scaled(size).ok_or_else(|| {
            CameraError::Invalid(format!(
                "obraz ma {} × {}, a obiektyw skalibrowano dla {} × {} — ustaw tę samą rozdzielczość albo powtórz kalibrację",
                size[0], size[1], l.size[0], l.size[1]
            ))
        }),
    }
}

impl Alignment {
    /// `pairs`: piksel obrazu i jego położenie na stole (mm).
    pub fn fit(
        lens: Option<&Lens>,
        size: [u32; 2],
        pairs: &[(P2, P2)],
        method: AlignMethod,
    ) -> Result<Alignment, CameraError> {
        if pairs.len() < 4 {
            return Err(CameraError::Invalid(format!(
                "wyrównanie potrzebuje co najmniej 4 punktów, a jest {}",
                pairs.len()
            )));
        }
        if pairs
            .iter()
            .flat_map(|p| [p.0, p.1])
            .flatten()
            .any(|v| !v.is_finite())
        {
            return Err(CameraError::Invalid("punkty: liczby skończone".into()));
        }
        let l = lens_for(lens, size)?;
        let pts: Vec<(P2, P2)> = pairs
            .iter()
            .map(|(px, mm)| {
                l.unproject(*px).map(|n| (n, *mm)).ok_or_else(|| {
                    CameraError::Invalid(format!(
                        "punkt {:.0}, {:.0} leży poza zakresem obiektywu",
                        px[0], px[1]
                    ))
                })
            })
            .collect::<Result<_, _>>()?;
        let bad = || {
            CameraError::Invalid(
                "punkty nie wyznaczają położenia stołu: leżą na jednej prostej albo się powtarzają"
                    .into(),
            )
        };
        let back = homography_fit(&pts).ok_or_else(bad)?;
        let h = inverse(&back).ok_or_else(bad)?;
        // stół musi leżeć po jednej stronie płaszczyzny kamery
        let side = |p: P2| h[6] * p[0] + h[7] * p[1] + h[8];
        let s0 = side(pairs[0].1);
        if pairs.iter().any(|p| side(p.1) * s0 <= 0.0) {
            return Err(bad());
        }
        let h = if s0 < 0.0 { h.map(|v| -v) } else { h };
        let e: Vec<f64> = pts
            .iter()
            .filter_map(|(n, mm)| apply(&back, *n).map(|q| (q[0] - mm[0]).hypot(q[1] - mm[1])))
            .collect();
        let measured = pairs.len() > 4;
        Ok(Alignment {
            h,
            size,
            method,
            points: pairs.len(),
            rms: measured.then(|| (e.iter().map(|v| v * v).sum::<f64>() / e.len() as f64).sqrt()),
            max: measured.then(|| e.iter().copied().fold(0.0, f64::max)),
        })
    }

    /// Homografia dla płaszczyzny `z` mm nad stołem: grubszy materiał leży bliżej kamery.
    pub fn at_height(&self, lens: Option<&Lens>, z: f64) -> Result<M3, CameraError> {
        if z == 0.0 {
            return Ok(self.h);
        }
        if lens.is_none() {
            return Err(CameraError::Invalid(
                "poprawka na grubość materiału wymaga kalibracji obiektywu".into(),
            ));
        }
        let (r, t) = plane_pose(&self.h)
            .ok_or_else(|| CameraError::Invalid("wyrównanie jest uszkodzone".into()))?;
        let t: [f64; 3] = std::array::from_fn(|i| t[i] + z * r[i * 3 + 2]);
        if t[2] <= 0.0 {
            return Err(CameraError::Invalid(
                "grubość materiału sięga kamery".into(),
            ));
        }
        Ok([r[0], r[1], t[0], r[3], r[4], t[1], r[6], r[7], t[2]])
    }
}

/// Prostokąt stołu w mm [x0, y0, x1, y1] i gęstość obrazu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bed {
    pub bbox: [f64; 4],
    pub px_per_mm: f64,
}

impl Bed {
    /// Obraz stołu o dłuższym boku najwyżej `side` pikseli.
    pub fn fit(bbox: [f64; 4], side: u32) -> Result<Bed, CameraError> {
        let (w, h) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
        if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
            return Err(CameraError::Invalid("bbox: pusty obszar".into()));
        }
        Ok(Bed {
            bbox,
            px_per_mm: f64::from(side) / w.max(h),
        })
    }

    pub fn size(&self) -> [u32; 2] {
        let s = |v: f64| ((v * self.px_per_mm).round() as u32).clamp(1, 8192);
        [
            s(self.bbox[2] - self.bbox[0]),
            s(self.bbox[3] - self.bbox[1]),
        ]
    }
}

/// Obraz RGBA; alfa 0 = kamera tego miejsca nie widzi.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

/// Kamera do złożenia obrazu stołu.
pub struct Look<'a> {
    pub frame: &'a Frame,
    pub lens: Option<&'a Lens>,
    pub alignment: &'a Alignment,
}

/// Obraz stołu z jednej albo kilku kamer; w częściach wspólnych obrazy przechodzą płynnie
/// jeden w drugi. Górny wiersz obrazu to największe y.
pub fn bed_image(looks: &[Look], bed: Bed, height: f64) -> Result<Rgba, CameraError> {
    let [w, h] = bed.size();
    let mut sum = vec![[0f32; 4]; w as usize * h as usize];
    for k in looks {
        let size = [k.frame.w, k.frame.h];
        let lens = lens_for(k.lens, size)?;
        let m = k.alignment.at_height(k.lens, height)?;
        let limit = lens.limit().powi(2);
        let (fw, fh) = (f64::from(size[0]), f64::from(size[1]));
        for (i, s) in sum.iter_mut().enumerate() {
            let (x, y) = (i % w as usize, i / w as usize);
            let p = [
                bed.bbox[0] + (x as f64 + 0.5) / bed.px_per_mm,
                bed.bbox[3] - (y as f64 + 0.5) / bed.px_per_mm,
            ];
            if m[6] * p[0] + m[7] * p[1] + m[8] <= 0.0 {
                continue;
            }
            let Some(n) = apply(&m, p) else { continue };
            if n[0] * n[0] + n[1] * n[1] > limit {
                continue;
            }
            let q = lens.project(n);
            let Some(c) = k.frame.sample(q[0], q[1]) else {
                continue;
            };
            // waga maleje do brzegu kadru, więc szwy nie są widoczne
            let edge = (q[0].min(fw - q[0]) / fw).min(q[1].min(fh - q[1]) / fh);
            let v = (edge.max(0.0) as f32).powi(2) + 1e-6;
            for j in 0..3 {
                s[j] += c[j] * v;
            }
            s[3] += v;
        }
    }
    let data = sum
        .iter()
        .flat_map(|s| {
            if s[3] > 0.0 {
                let c = |v: f32| (v / s[3]).round().clamp(0.0, 255.0) as u8;
                [c(s[0]), c(s[1]), c(s[2]), 255]
            } else {
                [0; 4]
            }
        })
        .collect();
    Ok(Rgba { w, h, data })
}

/// Obraz bez zniekształceń obiektywu, w tej samej rozdzielczości.
pub fn undistort(frame: &Frame, lens: &Lens) -> Result<Rgba, CameraError> {
    let l = lens_for(Some(lens), [frame.w, frame.h])?;
    let limit = l.limit().powi(2);
    let mut data = Vec::with_capacity(frame.w as usize * frame.h as usize * 4);
    for y in 0..frame.h {
        for x in 0..frame.w {
            let n = [
                (f64::from(x) + 0.5 - l.c[0]) / l.f[0],
                (f64::from(y) + 0.5 - l.c[1]) / l.f[1],
            ];
            let c = (n[0] * n[0] + n[1] * n[1] <= limit)
                .then(|| l.project(n))
                .and_then(|q| frame.sample(q[0], q[1]));
            data.extend(c.map_or([0; 4], |c| {
                [
                    c[0].round() as u8,
                    c[1].round() as u8,
                    c[2].round() as u8,
                    255,
                ]
            }));
        }
    }
    Ok(Rgba {
        w: frame.w,
        h: frame.h,
        data,
    })
}

impl Rgba {
    /// Rozmycie tła o promieniu `r` pikseli: trzy przebiegi średniej, jak rozkład Gaussa.
    pub fn blur(&mut self, r: usize) {
        if r == 0 {
            return;
        }
        let (w, h) = (self.w as usize, self.h as usize);
        let mut px: Vec<[f32; 4]> = self
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                // przezroczyste piksele nie przyciemniają sąsiadów
                let a = f32::from(c[3]) / 255.0;
                [
                    f32::from(c[0]) * a,
                    f32::from(c[1]) * a,
                    f32::from(c[2]) * a,
                    a,
                ]
            })
            .collect();
        let mut line = Vec::new();
        for _ in 0..3 {
            for y in 0..h {
                average(&mut px, y * w, 1, w, r, &mut line);
            }
            for x in 0..w {
                average(&mut px, x, w, h, r, &mut line);
            }
        }
        for (o, p) in self.data.as_chunks_mut::<4>().0.iter_mut().zip(&px) {
            if o[3] > 0 && p[3] > 0.0 {
                for i in 0..3 {
                    o[i] = (p[i] / p[3]).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    /// PNG z przezroczystością.
    pub fn png(&self) -> Result<Vec<u8>, CameraError> {
        crate::frame::encode_png(&self.data, self.w, self.h, true)
    }
}

/// Średnia krocząca po linii `n` pikseli od `at` co `step`.
fn average(
    px: &mut [[f32; 4]],
    at: usize,
    step: usize,
    n: usize,
    r: usize,
    line: &mut Vec<[f32; 4]>,
) {
    line.clear();
    line.extend((0..n).map(|i| px[at + i * step]));
    let mut s = [0f64; 4];
    for p in line.iter().take(r + 1) {
        for k in 0..4 {
            s[k] += f64::from(p[k]);
        }
    }
    for i in 0..n {
        let count = ((i + r).min(n - 1) + 1 - i.saturating_sub(r)) as f64;
        px[at + i * step] = s.map(|v| (v / count) as f32);
        for k in 0..4 {
            if i + r + 1 < n {
                s[k] += f64::from(line[i + r + 1][k]);
            }
            if i >= r {
                s[k] -= f64::from(line[i - r][k]);
            }
        }
    }
}
