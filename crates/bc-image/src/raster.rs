//! Obraz na siatce lasera (ADR 0017 §4–§6).

use std::sync::{Arc, Mutex, OnceLock};

use bc_doc::{HalftoneShape, ImageMode, ImageSettings};
use bc_geom::{Affine, Point};

use crate::curve::Curve;
use crate::decoded::{Decoded, Samples, Tile};
use crate::diffuse::{dither, is_diffusion, pulses, Bits};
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
    /// Ostrzenie i szkic: siła i rozmyte otoczenie.
    sharpen: Option<(f64, Blur)>,
    sketch: Option<(f64, Blur)>,
    /// Halftone: progi komórki i przejście piksel siatki → komórka.
    dots: Option<(&'static [u16], Affine)>,
    /// Pulse: komórka i najkrótszy impuls w punktach.
    pulse: (usize, usize),
    /// Krzywa mocy Grayscale na wartościach wyjściowych.
    power: Option<[u8; 256]>,
    /// Krzywa mocy z pełną rozdzielczością (Depth16).
    fine: Option<Curve>,
    /// Tryb Slice: warstwa (od 0) i liczba warstw; bez warstwy wynik to suma wszystkich.
    slice: Option<u32>,
    slices: u32,
    bits: OnceLock<Arc<Bits>>,
    key: Option<String>,
}

fn invalid(m: impl Into<String>) -> ImageError {
    ImageError::Invalid(m.into())
}

/// Korekty tonalne (ADR 0018 §1): progi czerni i bieli, wyrównanie histogramu, jasność,
/// kontrast, gamma, krzywa, negatyw.
struct Tone<'a> {
    s: &'a ImageSettings,
    contrast: f64,
    /// Dystrybuanta odcieni przyciętego obrazu.
    equal: Option<Vec<f32>>,
    curve: Option<Curve>,
}

impl<'a> Tone<'a> {
    fn new(s: &'a ImageSettings, src: Option<&Decoded>) -> Tone<'a> {
        let mut t = Tone {
            s,
            contrast: ((s.contrast.min(99.9) + 100.0) / 200.0 * std::f64::consts::FRAC_PI_2).tan(),
            equal: None,
            curve: Curve::new(&s.curve),
        };
        if let (true, Some(d)) = (s.equalize, src) {
            t.equal = Some(t.histogram(d));
        }
        t
    }

    fn histogram(&self, d: &Decoded) -> Vec<f32> {
        // do 4 MPix wystarcza do rozkładu odcieni
        let n = |l: usize| {
            let (w, h) = d.level_size(l);
            u64::from(w) * u64::from(h)
        };
        let k = (0..d.level_count()).find(|&l| n(l) <= 4 << 20).unwrap_or(0);
        let l = &d.levels[k];
        let [x, y, w, h] = self.s.crop.unwrap_or([0, 0, d.width, d.height]);
        let (x, y) = ((x >> k).min(l.w - 1), (y >> k).min(l.h - 1));
        let (x1, y1) = (
            (x + (w >> k).max(1)).min(l.w),
            (y + (h >> k).max(1)).min(l.h),
        );
        let mut c = vec![0f32; 65536];
        let mut count = vec![0u32; 65536];
        for v in y..y1 {
            for u in x..x1 {
                count[(self.levels(f64::from(l.at(u, v)) / 65535.0) * 65535.0).round() as usize] +=
                    1;
            }
        }
        let first = count.iter().find(|&&c| c > 0).map_or(0, |&c| c);
        let all: u64 = count.iter().map(|&c| u64::from(c)).sum();
        let rest = all - u64::from(first);
        if rest == 0 {
            // jednolity obraz: bez zmian
            return (0..65536).map(|i| i as f32 / 65535.0).collect();
        }
        let mut sum = 0u64;
        for (o, n) in c.iter_mut().zip(&count) {
            sum += u64::from(*n);
            *o = (sum.saturating_sub(u64::from(first)) as f64 / rest as f64) as f32;
        }
        c
    }

    fn levels(&self, v: f64) -> f64 {
        let (b, w) = (
            f64::from(self.s.black_point) / 255.0,
            f64::from(self.s.white_point) / 255.0,
        );
        ((v - b) / (w - b)).clamp(0.0, 1.0)
    }

    /// Jedna wartość 0–1.
    fn at(&self, v: f64) -> f64 {
        let mut v = self.levels(v);
        if let Some(c) = &self.equal {
            v = f64::from(c[(v * 65535.0).round() as usize]);
        }
        let v = ((v + self.s.brightness / 100.0 - 0.5) * self.contrast + 0.5).clamp(0.0, 1.0);
        let mut v = v.powf(1.0 / self.s.gamma);
        if let Some(c) = &self.curve {
            v = (c.at(v * 255.0) / 255.0).clamp(0.0, 1.0);
        }
        if self.s.negative {
            1.0 - v
        } else {
            v
        }
    }
}

/// Tablica korekt dla 256 poziomów — wyświetlanie na obszarze roboczym. Wyrównanie
/// histogramu wymaga obrazu; bez niego jest pomijane.
pub fn tone_lut(s: &ImageSettings, src: Option<&Decoded>) -> [u8; 256] {
    if s.pass_through {
        return std::array::from_fn(|i| i as u8);
    }
    let t = Tone::new(s, src);
    std::array::from_fn(|i| (t.at(i as f64 / 255.0) * 255.0).round() as u8)
}

/// Rozmyte otoczenie punktu: 3 × 3 próbki z poziomu piramidy o zbliżonym rozmiarze.
/// Nie wymaga liczenia całego obrazu, więc każdy kafelek daje ten sam wynik.
#[derive(Debug)]
struct Blur {
    level: usize,
    /// Odstępy próbek w pikselach oryginału: wzdłuż wiersza i kolumny siatki.
    dx: (f64, f64),
    dy: (f64, f64),
}

impl Blur {
    /// `sigma` w punktach siatki; wagi 1-2-1 z odstępem d mają odchylenie d/√2.
    fn new(sigma: f64, map: &Affine, src: &Decoded) -> Blur {
        let d = sigma * std::f64::consts::SQRT_2;
        let [a, b, c, e, _, _] = map.as_coeffs().map(|v| v * d);
        let step = a.hypot(b).max(c.hypot(e));
        let level = (step.log2() + 1e-6).floor().max(0.0) as usize;
        Blur {
            level: level.min(src.level_count() - 1),
            dx: (a, b),
            dy: (c, e),
        }
    }
}

/// Komórka kropki Halftone: `CELL × CELL` progów 0–65535, najwyższe w środku kropki.
const CELL: usize = 256;

/// Progi wyrównane do rozkładu: przy szarości g wiązkę ma dokładnie 1 − g komórki.
fn dot_cell(shape: HalftoneShape) -> &'static [u16] {
    static CELLS: [OnceLock<Vec<u16>>; 4] = [const { OnceLock::new() }; 4];
    CELLS[shape as usize].get_or_init(|| {
        let f = |i: usize| {
            let c = |k: usize| (k as f64 + 0.5) / CELL as f64 - 0.5;
            let (u, v) = (c(i % CELL), c(i / CELL));
            let w = |t: f64| (t * std::f64::consts::TAU).cos();
            match shape {
                HalftoneShape::Round => w(u) + w(v),
                HalftoneShape::Ellipse => w(u) + 0.6 * w(v),
                HalftoneShape::Diamond => -(u.abs() + v.abs()),
                HalftoneShape::Line => w(v),
            }
        };
        let mut order: Vec<(f64, usize)> = (0..CELL * CELL).map(|i| (f(i), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out = vec![0u16; CELL * CELL];
        let n = order.len();
        let mut a = 0;
        while a < n {
            // punkty o tej samej wartości dostają wspólny próg
            let mut b = a + 1;
            while b < n && order[b].0 - order[a].0 < 1e-9 {
                b += 1;
            }
            let t = ((a + b) as f64 / 2.0 / n as f64 * 65535.0) as u16;
            for (_, i) in &order[a..b] {
                out[*i] = t;
            }
            a = b;
        }
        out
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

/// Próg jasności warstwy `i` z `n`: ciemniejsze piksele są w niej wypalane.
fn slice_limit(i: u32, n: u32) -> i32 {
    ((1.0 - (f64::from(i) + 0.5) / f64::from(n)) * 65535.0).ceil() as i32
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
        let lut = if s.pass_through {
            Vec::new()
        } else {
            let t = Tone::new(s, Some(&src));
            (0..=65535u32)
                .map(|i| (t.at(f64::from(i) / 65535.0) * 65535.0).round() as u16)
                .collect()
        };
        let on = |b: bool| b && !s.pass_through;
        let sharpen = on(s.sharpen > 0.0)
            .then(|| (s.sharpen / 100.0, Blur::new(s.sharpen_radius, &map, &src)));
        let sketch = on(s.mode == ImageMode::Sketch)
            .then(|| (s.sketch.strength, Blur::new(s.sketch.radius, &map, &src)));
        let dots = on(s.mode == ImageMode::Halftone).then(|| {
            // środek piksela → mm w układzie linii → komórki obrócone o kąt rastra
            let k = s.halftone.lpi / 25.4;
            let cell = Affine::scale(k)
                * Affine::rotate((angle - s.halftone.angle).to_radians())
                * grid_to_frame;
            (dot_cell(s.halftone.shape), cell)
        });
        let points = |mm: f64| (mm / px).round().max(1.0) as usize;
        let cell = points(s.pulse.cell);
        let pulse = (
            cell,
            ((s.pulse.min / px - 1e-6).ceil().max(1.0) as usize).min(cell),
        );
        let power = Curve::new(&s.power_curve).map(|c| {
            std::array::from_fn(|v| match v {
                255 => 255,
                v => {
                    let p = c.at((255 - v) as f64 / 2.55).clamp(0.0, 100.0);
                    (255.0 - p * 2.55).round() as u8
                }
            })
        });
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
            sharpen,
            sketch,
            dots,
            pulse,
            power,
            fine: Curve::new(&s.power_curve),
            slice: None,
            slices: s.depth.slices,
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
        !self.pass
            && match self.mode {
                ImageMode::Grayscale | ImageMode::Depth | ImageMode::Depth16 => false,
                ImageMode::Slice => self.slice.is_some(),
                _ => true,
            }
    }

    /// Tylko warstwa `i` trybu Slice (0 = od powierzchni).
    pub fn slice(mut self, i: u32) -> Raster {
        if self.mode == ImageMode::Slice {
            self.slice = Some(i.min(self.slices - 1));
        }
        self
    }

    /// Czy moc ma 65 536 poziomów i trzeba czytać ją przez [`Raster::row16`].
    pub fn is_deep(&self) -> bool {
        !self.pass && self.mode == ImageMode::Depth16
    }

    /// Wiersz z pełną rozdzielczością: 0 = pełna moc, 65535 = bez wiązki.
    pub fn row16(&self, y: u32, out: &mut [u16]) {
        let mut buf = vec![0i32; self.cols as usize];
        self.tones(y, 0, &mut buf);
        for (o, v) in out.iter_mut().zip(buf) {
            *o = match (&self.fine, v) {
                (_, v) if !(0..65535).contains(&v) => 65535,
                (Some(c), v) => {
                    let p = c.at(f64::from(65535 - v) / 655.35).clamp(0.0, 100.0);
                    (65535.0 - p * 655.35).round() as u16
                }
                (None, v) => v as u16,
            };
        }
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
        let plain = self.sharpen.is_none()
            && self.sketch.is_none()
            && b == 0.0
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
                    self.spatial(u, v)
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

    /// Jasność po ostrzeniu, korektach i szkicu.
    fn spatial(&self, u: f64, v: f64) -> i32 {
        let mut s = self.sample(u, v);
        if let Some((k, b)) = &self.sharpen {
            let v0 = f64::from(s);
            s = (v0 + k * (v0 - f64::from(self.blurred(u, v, b)))).clamp(0.0, 65535.0) as u16;
        }
        let s = self.adjust(s);
        let Some((k, b)) = &self.sketch else {
            return s;
        };
        // ciemniejsze od otoczenia = kreska; płaskie pola dają zero, także czarne
        // (dolna granica mianownika: w głębokim cieniu różnica jednego poziomu to szum)
        const FLOOR: f64 = 65535.0 * 0.03;
        let around = f64::from(self.adjust(self.blurred(u, v, b)));
        let q = ((around - f64::from(s)) / around.max(FLOOR)).max(0.0);
        ((1.0 - k * q).max(0.0) * 65535.0) as i32
    }

    fn blurred(&self, u: f64, v: f64, b: &Blur) -> u16 {
        const W: [(f64, f64); 3] = [(-1.0, 0.25), (0.0, 0.5), (1.0, 0.25)];
        let mut sum = 0.0;
        for (j, wj) in W {
            for (i, wi) in W {
                sum += wi
                    * wj
                    * self.bilinear(
                        u + i * b.dx.0 + j * b.dy.0,
                        v + i * b.dx.1 + j * b.dy.1,
                        b.level,
                    );
            }
        }
        sum as u16
    }

    /// Jasność w punkcie oryginału: poziom piramidy, interpolacja, ewentualnie 2 × 2 próbki.
    fn sample(&self, u: f64, v: f64) -> u16 {
        if self.taps == 1 {
            return self.bilinear(u, v, self.level) as u16;
        }
        let [a, b, c, d, _, _] = self.map.as_coeffs().map(|v| v * 0.25);
        let s: f64 = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            .iter()
            .map(|(i, j)| self.bilinear(u + a * i + c * j, v + b * i + d * j, self.level))
            .sum();
        (s / 4.0) as u16
    }

    fn bilinear(&self, u: f64, v: f64, level: usize) -> f64 {
        let l = &self.src.levels[level];
        let k = 1.0 / (1u64 << level) as f64;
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
                let tone = |y: u32, row: &mut [i32]| self.tones(y, 0, row);
                Arc::new(if self.mode == ImageMode::Pulse {
                    pulses(self.cols, self.rows, self.pulse.0, self.pulse.1, &tone)
                } else {
                    dither(self.mode, self.cols, self.rows, &tone)
                })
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
        if self.is_binary() && (is_diffusion(self.mode) || self.mode == ImageMode::Pulse) {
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
                ImageMode::Halftone if !self.pass => {
                    let Some((cell, m)) = &self.dots else {
                        continue;
                    };
                    let p = *m * Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                    let i = |v: f64| ((v - v.floor()) * CELL as f64) as usize % CELL;
                    i32::from(cell[i(p.y) * CELL + i(p.x)])
                }
                // warstwa i wypala miejsca głębsze niż jej środek
                ImageMode::Slice if !self.pass => match self.slice {
                    Some(i) => slice_limit(i, self.slices),
                    None => {
                        let k = (0..self.slices)
                            .take_while(|i| v < slice_limit(*i, self.slices))
                            .count() as u32;
                        *o = (255 - (k * 255 + self.slices / 2) / self.slices) as u8;
                        continue;
                    }
                },
                _ => {
                    let v = ((v + 128) / 257) as u8;
                    *o = match &self.power {
                        Some(p) if !self.pass => p[usize::from(v)],
                        _ => v,
                    };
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
