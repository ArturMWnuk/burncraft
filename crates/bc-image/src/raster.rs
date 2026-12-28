//! Obraz na siatce lasera (ADR 0017 §4–§6).

use std::sync::{Arc, Mutex, OnceLock};

use bc_doc::{ImageMode, ImageSettings};
use bc_geom::{Affine, Point};

use crate::decoded::{Decoded, Samples, Tile};
use crate::diffuse::{dither, is_diffusion, Bits};
use crate::ImageError;

/// Najwięcej pikseli siatki lasera.
pub const MAX_GRID: f64 = 2.0e9;
const MAX_GRID_SIDE: f64 = 500_000.0;

/// Położenie obrazu: prostokąt `w × h` mm od (0, 0) i jego transformacja do świata.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub w: f64,
    pub h: f64,
    pub affine: Affine,
}

/// Siatka lasera w układzie obróconym o kąt skanowania.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// Lewy dolny róg (układ obrócony), mm.
    pub origin: Point,
    /// Kąt linii skanowania, stopnie.
    pub angle: f64,
    /// Piksel wzdłuż linii i odstęp linii, mm.
    pub px: f64,
    pub py: f64,
}

/// Przetworzony obraz. Piksele: 0 = pełna moc, 255 = bez wiązki; wiersze od góry.
#[derive(Debug)]
pub struct Raster {
    src: Arc<Decoded>,
    grid: Grid,
    cols: u32,
    rows: u32,
    mode: ImageMode,
    threshold: i32,
    /// Korekty tonalne: jasność 0–65535 → 0–65535.
    lut: Vec<u16>,
    pass: bool,
    exact: bool,
    /// Środek piksela siatki (kolumna, wiersz) → piksel oryginału.
    map: Affine,
    /// Okno przycięcia w pikselach oryginału: x0, y0, x1, y1.
    window: [f64; 4],
    /// Poziom piramidy i liczba próbek na oś.
    level: usize,
    taps: u32,
    /// Krawędzie maski w pikselach siatki i odwrócenie.
    mask: Option<(Vec<(Point, Point)>, bool)>,
    bits: OnceLock<Arc<Bits>>,
    key: Option<String>,
}

fn invalid(m: impl Into<String>) -> ImageError {
    ImageError::Invalid(m.into())
}

/// Korekta tonalna jednej wartości 0–1: jasność, kontrast, gamma, negatyw.
fn tone(s: &ImageSettings, v: f64) -> f64 {
    let k = ((s.contrast.min(99.9) + 100.0) / 200.0 * std::f64::consts::FRAC_PI_2).tan();
    let v = ((v + s.brightness / 100.0 - 0.5) * k + 0.5).clamp(0.0, 1.0);
    let v = v.powf(1.0 / s.gamma);
    if s.negative {
        1.0 - v
    } else {
        v
    }
}

/// Tablica korekt dla 256 poziomów — wyświetlanie na obszarze roboczym.
pub fn tone_lut(s: &ImageSettings) -> [u8; 256] {
    std::array::from_fn(|i| {
        if s.pass_through {
            i as u8
        } else {
            (tone(s, i as f64 / 255.0) * 255.0).round() as u8
        }
    })
}

/// Rangi 0–63 komórki 8 × 8: niższy próg = piksel dłużej biały.
fn ordered_rank(x: u32, y: u32) -> i32 {
    let (x, a) = (x & 7, (x ^ y) & 7);
    let bit = |v: u32, i: u32| ((v >> i) & 1) as i32;
    (0..3).fold(0, |r, i| r * 4 + 2 * bit(a, i) + bit(x, i))
}

fn newsprint_ranks() -> &'static [i32; 64] {
    static R: OnceLock<[i32; 64]> = OnceLock::new();
    R.get_or_init(|| {
        // funkcja kropki: maksimum w środkach siatki obróconej o 45°
        let f = |i: usize| {
            let a = |v: usize| (v as f64 + 0.5) * std::f64::consts::PI / 4.0;
            a(i % 8).cos() * a(i / 8).cos()
        };
        let mut order: Vec<usize> = (0..64).collect();
        order.sort_by(|&a, &b| f(a).total_cmp(&f(b)).then(a.cmp(&b)));
        let mut r = [0; 64];
        for (rank, i) in order.into_iter().enumerate() {
            r[i] = rank as i32;
        }
        r
    })
}

/// Próg 0–65535 komórki o randze `r`.
fn cell_threshold(r: i32) -> i32 {
    (2 * r + 1) * 65535 / 128
}

impl Raster {
    /// Obraz na siatce o odstępie `interval` (albo DPI obrazu) pod kątem `angle` (°).
    pub fn new(
        src: Arc<Decoded>,
        s: &ImageSettings,
        p: &Placement,
        interval: f64,
        angle: f64,
    ) -> Result<Raster, ImageError> {
        s.validate().map_err(invalid)?;
        let (iw, ih) = (src.width, src.height);
        let [cx, cy, cw, ch] = s.crop.unwrap_or([0, 0, iw, ih]);
        let inside = |a: u32, n: u32, max: u32| a.checked_add(n).is_some_and(|e| e <= max);
        if !inside(cx, cw, iw) || !inside(cy, ch, ih) {
            return Err(invalid(format!("przycięcie poza obrazem {iw} × {ih} px")));
        }
        let (cx, cy, cw, ch) = (f64::from(cx), f64::from(cy), f64::from(cw), f64::from(ch));
        // układ lokalny (mm, y w górę) → układ linii skanowania
        let to_frame = Affine::rotate(-angle.to_radians()) * p.affine;
        if to_frame.determinant().abs() < 1e-18 {
            return Err(invalid("obraz ma zerową powierzchnię"));
        }
        let quad =
            [(0.0, 0.0), (p.w, 0.0), (p.w, p.h), (0.0, p.h)].map(|q| to_frame * Point::from(q));
        let min = |f: fn(&Point) -> f64| quad.iter().map(f).fold(f64::MAX, f64::min);
        let max = |f: fn(&Point) -> f64| quad.iter().map(f).fold(f64::MIN, f64::max);
        let (x0, x1, y0, y1) = (min(|q| q.x), max(|q| q.x), min(|q| q.y), max(|q| q.y));
        // piksel oryginału jako wektory w układzie linii
        let [a, b, c, d, _, _] = to_frame.as_coeffs();
        let (ux, uy) = (a * p.w / cw, b * p.w / cw);
        let (vx, vy) = (c * p.h / ch, d * p.h / ch);
        let straight = |m: f64, n: f64| n.abs() < 1e-6 * m.abs();
        let mut exact = false;
        let (px, py) = if s.pass_through {
            if straight(ux, uy) && straight(vy, vx) {
                exact = true;
                (ux.abs(), vy.abs())
            } else if straight(uy, ux) && straight(vx, vy) {
                exact = true;
                (vx.abs(), uy.abs())
            } else {
                (ux.hypot(uy), vx.hypot(vy))
            }
        } else {
            let p = s.dpi.map_or(interval, |d| 25.4 / d);
            (p, p)
        };
        if !(px > 0.0 && py > 0.0 && px.is_finite() && py.is_finite()) {
            return Err(invalid("odstęp linii musi być > 0"));
        }
        let cols = ((x1 - x0) / px - 1e-6).ceil().max(1.0);
        let rows = ((y1 - y0) / py - 1e-6).ceil().max(1.0);
        if cols * rows > MAX_GRID || cols > MAX_GRID_SIDE || rows > MAX_GRID_SIDE {
            return Err(ImageError::TooLarge(format!(
                "{cols} × {rows} punktów lasera — zwiększ odstęp linii albo zmniejsz DPI obrazu"
            )));
        }
        // pierwszy wiersz zaczyna się równo z górną krawędzią
        let origin = Point::new(x0, y1 - rows * py);
        let grid = Grid {
            origin,
            angle,
            px,
            py,
        };
        let grid_to_frame = Affine::new([px, 0.0, 0.0, -py, x0, y1]);
        let grid_to_local = to_frame.inverse() * grid_to_frame;
        // układ lokalny → piksele oryginału (y w dół), z lustrem wewnątrz przycięcia
        let (sx, tx) = if s.mirror_x {
            (-cw / p.w, cx + cw)
        } else {
            (cw / p.w, cx)
        };
        let (sy, ty) = if s.mirror_y {
            (ch / p.h, cy)
        } else {
            (-ch / p.h, cy + ch)
        };
        let map = Affine::new([sx, 0.0, 0.0, sy, tx, ty]) * grid_to_local;
        let [ma, mb, mc, md, _, _] = map.as_coeffs();
        let step = ma.hypot(mb).max(mc.hypot(md));
        let (level, taps) = if s.pass_through {
            (0, 1)
        } else {
            let l = (step.log2() + 1e-6).floor().max(0.0) as usize;
            let l = l.min(src.level_count() - 1);
            (
                l,
                if step / (1u64 << l) as f64 > 1.25 {
                    2
                } else {
                    1
                },
            )
        };
        let mask = match &s.mask {
            None => None,
            Some(m) => {
                let mut path = bc_geom::parse_svg_path(&m.d).map_err(invalid)?;
                path.apply_affine(grid_to_local.inverse());
                let mut edges = Vec::new();
                for poly in bc_geom::flatten(&path, 0.1) {
                    for i in 0..poly.len() {
                        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                        if a.y != b.y {
                            edges.push((a, b));
                        }
                    }
                }
                Some((edges, m.invert))
            }
        };
        let lut = (0..=65535u32)
            .map(|i| (tone(s, f64::from(i) / 65535.0) * 65535.0).round() as u16)
            .collect();
        Ok(Raster {
            src,
            grid,
            cols: cols as u32,
            rows: rows as u32,
            mode: s.mode,
            threshold: i32::from(s.threshold) * 257,
            lut,
            pass: s.pass_through,
            exact,
            map,
            window: [cx, cy, cx + cw, cy + ch],
            level,
            taps,
            mask,
            bits: OnceLock::new(),
            key: None,
        })
    }

    /// Wynik ditheru będzie wspólny dla wszystkich rasterów o tych samych ustawieniach.
    pub(crate) fn shared(mut self, source: &str, s: &ImageSettings) -> Raster {
        self.key = Some(format!(
            "{source}|{s:?}|{:?}|{}|{}|{:?}",
            self.grid, self.cols, self.rows, self.map
        ));
        self
    }

    pub fn cols(&self) -> u32 {
        self.cols
    }

    pub fn rows(&self) -> u32 {
        self.rows
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Pass-through: czy każdy piksel pliku trafia dokładnie w jeden piksel lasera.
    pub fn exact(&self) -> bool {
        self.exact
    }

    /// Czy wynik ma tylko dwa stany: wiązka i brak wiązki.
    pub fn is_binary(&self) -> bool {
        !self.pass && self.mode != ImageMode::Grayscale
    }

    /// Róg i boki siatki w świecie: punkt lewy dolny, wektor wiersza, wektor kolumny.
    pub fn corners(&self) -> [Point; 4] {
        let r = Affine::rotate(self.grid.angle.to_radians());
        let (w, h) = (
            f64::from(self.cols) * self.grid.px,
            f64::from(self.rows) * self.grid.py,
        );
        let o = self.grid.origin;
        [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| r * Point::new(o.x + x, o.y + y))
    }

    /// Jasność wiersza `y` od kolumny `x0`: 0–65535, −1 poza obrazem i maską.
    fn tones(&self, y: u32, x0: u32, out: &mut [i32]) {
        let [a, b, c, d, e, f] = self.map.as_coeffs();
        let yy = f64::from(y) + 0.5;
        let (u0, v0) = (c * yy + e, d * yy + f);
        let [wx0, wy0, wx1, wy1] = self.window;
        // szybka ścieżka: jeden piksel siatki = jeden piksel oryginału, bez obrotu
        let first = (
            a * (f64::from(x0) + 0.5) + u0,
            b * (f64::from(x0) + 0.5) + v0,
        );
        let near_center = |v: f64| (v - v.floor() - 0.5).abs() < 1e-3;
        let drift = (a - 1.0).abs() * out.len() as f64;
        let plain = b == 0.0
            && self.level == 0
            && drift < 1e-3
            && near_center(first.0)
            && near_center(first.1)
            && first.0 > wx0
            && first.0 + out.len() as f64 - 1.0 < wx1
            && first.1 > wy0
            && first.1 < wy1;
        if plain {
            let l = &self.src.levels[0];
            let i = first.1 as usize * l.w as usize + first.0 as usize;
            let n = out.len();
            match &l.px {
                Samples::U8(v) => {
                    let t: [i32; 256] = std::array::from_fn(|k| self.adjust(k as u16 * 257));
                    for (o, s) in out.iter_mut().zip(&v[i..i + n]) {
                        *o = t[usize::from(*s)];
                    }
                }
                Samples::U16(v) => {
                    for (o, s) in out.iter_mut().zip(&v[i..i + n]) {
                        *o = self.adjust(*s);
                    }
                }
            }
        } else {
            for (i, o) in out.iter_mut().enumerate() {
                let x = f64::from(x0 + i as u32) + 0.5;
                let (u, v) = (a * x + u0, b * x + v0);
                *o = if u < wx0 || u >= wx1 || v < wy0 || v >= wy1 {
                    -1
                } else if self.pass {
                    i32::from(self.src.at(u as u32, v as u32))
                } else {
                    self.adjust(self.sample(u, v))
                };
            }
        }
        if let Some((edges, invert)) = &self.mask {
            let mut xs: Vec<f64> = edges
                .iter()
                .filter(|(p, q)| (p.y <= yy) != (q.y <= yy))
                .map(|(p, q)| p.x + (yy - p.y) * (q.x - p.x) / (q.y - p.y))
                .collect();
            xs.sort_by(f64::total_cmp);
            let mut k = 0;
            for (i, o) in out.iter_mut().enumerate() {
                let x = f64::from(x0 + i as u32) + 0.5;
                while k < xs.len() && xs[k] <= x {
                    k += 1;
                }
                if (k % 2 == 1) == *invert {
                    *o = -1;
                }
            }
        }
    }

    #[inline]
    fn adjust(&self, v: u16) -> i32 {
        i32::from(if self.pass {
            v
        } else {
            self.lut[usize::from(v)]
        })
    }

    /// Jasność w punkcie oryginału: poziom piramidy, interpolacja, ewentualnie 2 × 2 próbki.
    fn sample(&self, u: f64, v: f64) -> u16 {
        if self.taps == 1 {
            return self.bilinear(u, v) as u16;
        }
        let [a, b, c, d, _, _] = self.map.as_coeffs().map(|v| v * 0.25);
        let s: f64 = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            .iter()
            .map(|(i, j)| self.bilinear(u + a * i + c * j, v + b * i + d * j))
            .sum();
        (s / 4.0) as u16
    }

    fn bilinear(&self, u: f64, v: f64) -> f64 {
        let l = &self.src.levels[self.level];
        let k = 1.0 / (1u64 << self.level) as f64;
        let [wx0, wy0, wx1, wy1] = self.window;
        // piksele spoza przycięcia nie wpływają na brzeg
        let at = |v: f64, lo: f64, hi: f64, n: u32| {
            let v = v.clamp(lo + 0.5, hi - 0.5) * k - 0.5;
            let v = v.clamp(0.0, f64::from(n - 1));
            let i = v.floor();
            (i as u32, (i as u32 + 1).min(n - 1), v - i)
        };
        let (x0, x1, fx) = at(u, wx0, wx1, l.w);
        let (y0, y1, fy) = at(v, wy0, wy1, l.h);
        let g = |x, y| f64::from(l.at(x, y));
        let top = g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx;
        let bot = g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx;
        top * (1.0 - fy) + bot * fy + 0.5
    }

    fn bits(&self) -> &Arc<Bits> {
        /// Wspólne wyniki ditheru: ostatnio użyte, razem najwyżej tyle bajtów.
        const BUDGET: usize = 256 << 20;
        type Shared = Vec<(String, Arc<Bits>)>;
        static CACHE: OnceLock<Mutex<Shared>> = OnceLock::new();
        self.bits.get_or_init(|| {
            let run = || {
                Arc::new(dither(self.mode, self.cols, self.rows, &|y, row| {
                    self.tones(y, 0, row)
                }))
            };
            let Some(key) = &self.key else {
                return run();
            };
            let cache = CACHE.get_or_init(Default::default);
            let lock = || cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, b)) = lock().iter().find(|(k, _)| k == key) {
                return b.clone();
            }
            let b = run();
            let mut c = lock();
            c.push((key.clone(), b.clone()));
            while c.len() > 1 && c.iter().map(|(_, b)| b.bytes()).sum::<usize>() > BUDGET {
                c.remove(0);
            }
            b
        })
    }

    /// Piksele wiersza `y` od kolumny `x0`; `buf` to bufor roboczy.
    fn row_into(&self, y: u32, x0: u32, buf: &mut Vec<i32>, out: &mut [u8]) {
        if self.is_binary() && is_diffusion(self.mode) {
            let bits = self.bits();
            for (i, o) in out.iter_mut().enumerate() {
                *o = if bits.on(x0 + i as u32, y) { 0 } else { 255 };
            }
            return;
        }
        buf.resize(out.len(), 0);
        self.tones(y, x0, buf);
        for (i, (o, &v)) in out.iter_mut().zip(buf.iter()).enumerate() {
            let x = x0 + i as u32;
            let limit = match self.mode {
                _ if v < 0 => {
                    *o = 255;
                    continue;
                }
                ImageMode::Threshold if !self.pass => self.threshold,
                ImageMode::Ordered if !self.pass => cell_threshold(ordered_rank(x, y)),
                ImageMode::Newsprint if !self.pass => {
                    cell_threshold(newsprint_ranks()[((y & 7) * 8 + (x & 7)) as usize])
                }
                _ => {
                    *o = ((v + 128) / 257) as u8;
                    continue;
                }
            };
            *o = if v < limit { 0 } else { 255 };
        }
    }

    /// Cały wiersz (`cols` pikseli).
    pub fn row(&self, y: u32, out: &mut [u8]) {
        self.row_into(y, 0, &mut Vec::new(), &mut out[..self.cols as usize]);
    }

    /// Fragment przetworzonego obrazu (obcięty do siatki).
    pub fn tile(&self, x: u32, y: u32, w: u32, h: u32) -> Tile {
        let w = w.min(self.cols.saturating_sub(x));
        let h = h.min(self.rows.saturating_sub(y));
        let mut px = vec![0u8; w as usize * h as usize];
        if w > 0 {
            let mut buf = Vec::new();
            for (r, line) in px.chunks_mut(w as usize).enumerate() {
                self.row_into(y + r as u32, x, &mut buf, line);
            }
        }
        Tile { w, h, px }
    }

    pub fn render(&self) -> Vec<u8> {
        self.tile(0, 0, self.cols, self.rows).px
    }

    /// Pomniejszenie całego wyniku (średnia pikseli) mieszczące się w `max` px.
    pub fn thumbnail(&self, max: u32) -> Tile {
        let k = self.cols.max(self.rows).div_ceil(max.max(1)).max(1);
        let (w, h) = (self.cols.div_ceil(k), self.rows.div_ceil(k));
        let mut px = Vec::with_capacity(w as usize * h as usize);
        let mut line = vec![0u8; self.cols as usize];
        let mut buf = Vec::new();
        for ty in 0..h {
            let mut sum = vec![(0u64, 0u64); w as usize];
            for y in ty * k..((ty + 1) * k).min(self.rows) {
                self.row_into(y, 0, &mut buf, &mut line);
                for (s, c) in sum.iter_mut().zip(line.chunks(k as usize)) {
                    s.0 += c.iter().map(|&v| u64::from(v)).sum::<u64>();
                    s.1 += c.len() as u64;
                }
            }
            px.extend(sum.iter().map(|(s, n)| ((s + n / 2) / n) as u8));
        }
        Tile { w, h, px }
    }

    /// Podgląd 1:1 (REQ-06-042): fragment siatki powiększony `zoom` razy, ze śladem plamki
    /// o średnicy `spot` mm. Wiązka przesuwa się wzdłuż piksela, więc ślad to zaokrąglony pas.
    pub fn spot_tile(&self, x: u32, y: u32, w: u32, h: u32, zoom: u32, spot: f64) -> Tile {
        let zoom = zoom.max(1);
        let (gx, gy) = (self.grid.px, self.grid.py);
        let r = (spot / 2.0).clamp(0.0, 8.0 * gx.min(gy));
        let w = w.min(self.cols.saturating_sub(x));
        let h = h.min(self.rows.saturating_sub(y));
        // sąsiednie piksele, których ślad wchodzi na fragment
        let (mx, my) = ((r / gx).ceil() as u32 + 1, (r / gy).ceil() as u32 + 1);
        let (sx, sy) = (x.saturating_sub(mx), y.saturating_sub(my));
        let src = self.tile(sx, sy, w + x - sx + mx, h + y - sy + my);
        let (ow, oh) = (w * zoom, h * zoom);
        let mut px = vec![255u8; ow as usize * oh as usize];
        let z = f64::from(zoom);
        for (oy, line) in px.chunks_mut((ow as usize).max(1)).enumerate() {
            let fy = f64::from(y) + (oy as f64 + 0.5) / z;
            for (ry, row) in src.px.chunks((src.w as usize).max(1)).enumerate() {
                let dy = (f64::from(sy + ry as u32) + 0.5 - fy).abs() * gy;
                // bez plamki: zwykły prostokąt piksela
                let ext = if r == 0.0 {
                    if dy > gy / 2.0 {
                        continue;
                    }
                    0.0
                } else if dy > r {
                    continue;
                } else {
                    (r * r - dy * dy).sqrt() / gx
                };
                for (rx, &v) in row.iter().enumerate() {
                    if v == 255 {
                        continue;
                    }
                    let c = f64::from(sx + rx as u32) - f64::from(x);
                    let a = ((c - ext) * z - 0.5).ceil().max(0.0) as usize;
                    let b = ((c + 1.0 + ext) * z - 0.5).ceil().max(0.0) as usize;
                    let b = b.min(line.len());
                    for o in line.get_mut(a..b).into_iter().flatten() {
                        *o = (*o).min(v);
                    }
                }
            }
        }
        Tile { w: ow, h: oh, px }
    }
}
