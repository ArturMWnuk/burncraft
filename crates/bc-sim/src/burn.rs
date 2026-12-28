//! Przybliżona symulacja wypalenia (ADR 0018 §5): energia zadania rozłożona plamką
//! i przewodzeniem ciepła. Do porównywania ustawień, nie do przewidywania koloru.

use bc_doc::Document;
use bc_geom::{Point, Rect};
use bc_plan::{Job, SegKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{canvas, encode, Preview, PreviewOptions, RenderError};

/// Zdanie pokazywane przy każdym wyniku symulacji.
pub const BURN_NOTE: &str = "To przybliżenie do porównywania ustawień: nie zna materiału, ostrości, nadmuchu ani rozpędzania głowicy.";

/// Najwięcej punktów siatki dawek.
const MAX_CELLS: f64 = 24e6;

/// Laser i materiał symulacji.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BurnOptions {
    /// Moc optyczna lasera przy 100 %, W.
    pub watts: f64,
    /// Średnica plamki (1/e²), mm.
    pub spot: f64,
    /// Średnica strefy, na którą rozchodzi się ciepło, mm.
    pub heat: f64,
    /// Część energii rozchodząca się w strefie ciepła, 0–1.
    pub spread: f64,
    /// Dawka, przy której materiał ciemnieje w 63 %, J/mm².
    pub dose: f64,
}

impl Default for BurnOptions {
    fn default() -> Self {
        BurnOptions {
            watts: 10.0,
            spot: 0.1,
            heat: 0.4,
            spread: 0.2,
            dose: 0.5,
        }
    }
}

impl BurnOptions {
    pub fn validate(&self) -> Result<(), String> {
        let range = |name: &str, v: f64, lo: f64, hi: f64| {
            if v.is_finite() && v >= lo && v <= hi {
                Ok(())
            } else {
                Err(format!("{name}: {lo}–{hi}"))
            }
        };
        range("watts", self.watts, 0.01, 10_000.0)?;
        range("spot", self.spot, 0.005, 5.0)?;
        range("heat", self.heat, 0.005, 20.0)?;
        range("spread", self.spread, 0.0, 1.0)?;
        range("dose", self.dose, 0.0001, 1000.0)
    }
}

/// Dawka energii w obszarze; wiersze od góry.
#[derive(Debug, Clone)]
pub struct BurnMap {
    pub w: u32,
    pub h: u32,
    /// J/mm².
    pub dose: Vec<f32>,
    /// Energia całego zadania (także poza obszarem), J.
    pub energy: f64,
}

impl BurnMap {
    pub fn max(&self) -> f32 {
        self.dose.iter().copied().fold(0.0, f32::max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct BurnStats {
    /// Energia zadania, J.
    pub energy: f64,
    /// Największa dawka w pokazanym obszarze, J/mm².
    pub max_dose: f64,
}

/// Rozkłada energię zadania na siatkę `px_per_mm`.
pub fn burn_map(
    job: &Job,
    area: Rect,
    px_per_mm: f64,
    o: &BurnOptions,
) -> Result<BurnMap, RenderError> {
    o.validate().map_err(RenderError::Params)?;
    let (w, h) = (
        (area.width() * px_per_mm).round().max(1.0),
        (area.height() * px_per_mm).round().max(1.0),
    );
    if !(px_per_mm > 0.0 && w * h <= MAX_CELLS * 1.1) {
        return Err(RenderError::Params("za duży obszar symulacji".into()));
    }
    let (w, h) = (w as usize, h as usize);
    let mut grid = vec![0f32; w * h];
    let mut energy = 0.0;
    // energia w punkcie dzielona na cztery najbliższe środki pikseli
    let mut put = |x: f64, y: f64, e: f64| {
        let (x, y) = (x - 0.5, y - 0.5);
        let (i, j) = (x.floor(), y.floor());
        let (fx, fy) = (x - i, y - j);
        for (dx, dy, k) in [
            (0.0, 0.0, (1.0 - fx) * (1.0 - fy)),
            (1.0, 0.0, fx * (1.0 - fy)),
            (0.0, 1.0, (1.0 - fx) * fy),
            (1.0, 1.0, fx * fy),
        ] {
            let (a, b) = (i + dx, j + dy);
            if a >= 0.0 && b >= 0.0 && a < w as f64 && b < h as f64 {
                grid[b as usize * w + a as usize] += (e * k) as f32;
            }
        }
    };
    let px = |p: Point| ((p.x - area.x0) * px_per_mm, (area.y1 - p.y) * px_per_mm);
    let (fw, fh) = (w as f64 + 1.0, h as f64 + 1.0);
    for g in job.segments() {
        let watts = o.watts * g.power / 100.0;
        if watts <= 0.0 {
            continue;
        }
        let (a, b) = (px(g.from), px(g.to));
        if g.kind == SegKind::Dwell {
            energy += watts * g.dwell_s;
            put(a.0, a.1, watts * g.dwell_s);
            continue;
        }
        if g.kind != SegKind::Cut || g.speed <= 0.0 {
            continue;
        }
        let e = watts * g.from.distance(g.to) / g.speed;
        energy += e;
        // tylko część odcinka w obszarze
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (mut t0, mut t1) = (0f64, 1f64);
        for (p, d, max) in [(a.0, dx, fw), (a.1, dy, fh)] {
            if d.abs() < 1e-12 {
                if p < -1.0 || p > max {
                    t1 = -1.0;
                }
            } else {
                let (u, v) = ((-1.0 - p) / d, (max - p) / d);
                t0 = t0.max(u.min(v));
                t1 = t1.min(u.max(v));
            }
        }
        if t1 <= t0 {
            continue;
        }
        let n = (dx.hypot(dy) * (t1 - t0) * 2.0).ceil().max(1.0);
        let part = e * (t1 - t0) / n;
        for i in 0..n as usize {
            let t = t0 + (t1 - t0) * (i as f64 + 0.5) / n;
            put(a.0 + dx * t, a.1 + dy * t, part);
        }
    }
    // J na piksel → J/mm²
    let per = (px_per_mm * px_per_mm) as f32;
    grid.iter_mut().for_each(|v| *v *= per);
    // średnica 1/e² to cztery odchylenia; rozlanie na cztery piksele już trochę rozmywa
    let sigma = |d: f64| ((d / 4.0 * px_per_mm).powi(2) - 1.0 / 6.0).max(0.0).sqrt();
    let hot = o.spread > 0.0 && o.heat > o.spot;
    let mut wide = if hot { grid.clone() } else { Vec::new() };
    blur(&mut grid, w, h, sigma(o.spot));
    if hot {
        blur(&mut wide, w, h, sigma(o.heat));
        let k = o.spread as f32;
        for (a, b) in grid.iter_mut().zip(&wide) {
            *a = *a * (1.0 - k) + b * k;
        }
    }
    Ok(BurnMap {
        w: w as u32,
        h: h as u32,
        dose: grid,
        energy,
    })
}

/// Rozmycie Gaussa w dwóch przebiegach; energia uciekająca za brzeg znika.
fn blur(v: &mut [f32], w: usize, h: usize, sigma: f64) {
    if sigma < 0.05 {
        return;
    }
    let r = (sigma * 3.5).ceil() as usize;
    let mut k: Vec<f32> = (0..=2 * r)
        .map(|i| (-((i as f64 - r as f64) / sigma).powi(2) / 2.0).exp() as f32)
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|x| *x /= sum);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let part = h.div_ceil(threads).max(1);
    // wiersze
    std::thread::scope(|s| {
        for rows in v.chunks_mut(part * w) {
            let k = &k;
            s.spawn(move || {
                let mut pad = vec![0f32; w + 2 * r];
                for row in rows.chunks_mut(w) {
                    pad[r..r + w].copy_from_slice(row);
                    for (x, o) in row.iter_mut().enumerate() {
                        *o = pad[x..].iter().zip(k).map(|(a, b)| a * b).sum();
                    }
                }
            });
        }
    });
    // kolumny: suma całych wierszy z wagami
    let src = v.to_vec();
    std::thread::scope(|s| {
        for (t, rows) in v.chunks_mut(part * w).enumerate() {
            let (k, src) = (&k, &src);
            s.spawn(move || {
                for (i, row) in rows.chunks_mut(w).enumerate() {
                    let y = t * part + i;
                    row.fill(0.0);
                    for (j, c) in k.iter().enumerate() {
                        let q = y + j;
                        if q < r || q - r >= h {
                            continue;
                        }
                        let line = &src[(q - r) * w..(q - r + 1) * w];
                        row.iter_mut().zip(line).for_each(|(o, a)| *o += a * c);
                    }
                }
            });
        }
    });
}

/// Jasne drewno i zwęglenie: kolory umowne.
const LIGHT: [f64; 3] = [232.0, 209.0, 170.0];
const DARK: [f64; 3] = [38.0, 24.0, 16.0];

/// Obraz symulacji (`render_preview mode=burn_sim`, REQ-09-007).
pub fn render_burn(
    doc: &Document,
    job: &Job,
    opt: &PreviewOptions,
    o: &BurnOptions,
) -> Result<(Preview, BurnStats), RenderError> {
    o.validate().map_err(RenderError::Params)?;
    let (mut pm, _, area, s) = canvas(doc, opt)?;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    // siatka gęstsza od obrazu: przerwy między liniami są widoczne jako szarość
    let room = (MAX_CELLS / (w * h) as f64).sqrt().floor().max(1.0);
    let k = (2.0 / (o.spot * s)).ceil().clamp(1.0, room.min(8.0)) as usize;
    let exact = Rect::new(
        area.x0,
        area.y1 - h as f64 / s,
        area.x0 + w as f64 / s,
        area.y1,
    );
    let m = burn_map(job, exact, s * k as f64, o)?;
    let (mw, n) = (m.w as usize, (k * k) as f64);
    for (i, p) in pm.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let mut d = 0.0;
        for r in 0..k {
            let a = (y * k + r) * mw + x * k;
            for v in &m.dose[a..a + k] {
                d += 1.0 - (-f64::from(*v) / o.dose).exp();
            }
        }
        d /= n;
        let c = |j: usize| {
            // siatka obszaru roboczego prześwituje przez materiał
            let bg = [p.red(), p.green(), p.blue()][j];
            let base = LIGHT[j] * f64::from(bg) / 255.0;
            (base + (DARK[j] - base) * d).round().clamp(0.0, 255.0) as u8
        };
        if let Some(q) = tiny_skia::PremultipliedColorU8::from_rgba(c(0), c(1), c(2), 255) {
            *p = q;
        }
    }
    let stats = BurnStats {
        energy: m.energy,
        max_dose: f64::from(m.max()),
    };
    Ok((encode(pm, area, s)?, stats))
}
