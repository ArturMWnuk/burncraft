//! Raster z bitmapy (ADR 0011 §6): każdy piksel ma własną moc, przebiegi pikseli
//! o tej samej mocy są scalone w jeden odcinek. Obrazy dokumentu idą przez
//! [`image_moves`] (ADR 0017 §8); [`bitmap_op`] buduje operację z bitmapy podanej wprost.

use bc_doc::LayerMode;
use bc_geom::{Affine, Point};
use bc_image::Raster;

use crate::job::{Move, Op, OpKind, OpSettings};

/// Bitmapa w odcieniach szarości: 0 = czarny (moc maksymalna), 255 = biały (bez wiązki).
#[derive(Debug, Clone, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// Wiersze od góry, `width × height` bajtów.
    pub data: Vec<u8>,
    /// Lewy dolny róg obrazu, mm.
    pub origin: Point,
    /// Rozmiar piksela, mm.
    pub pixel: f64,
}

impl Bitmap {
    /// Wartość piksela (wiersz `row` od góry).
    pub fn at(&self, col: u32, row: u32) -> u8 {
        self.data[(row * self.width + col) as usize]
    }

    /// Środek piksela w mm.
    pub fn center(&self, col: u32, row: u32) -> Point {
        Point::new(
            self.origin.x + (col as f64 + 0.5) * self.pixel,
            self.origin.y + (self.height as f64 - row as f64 - 0.5) * self.pixel,
        )
    }
}

/// Parametry skanowania bitmapy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RasterParams {
    /// mm/s
    pub speed: f64,
    /// %
    pub power_min: f64,
    /// %
    pub power_max: f64,
    pub bidirectional: bool,
    /// Dobieg przed i za wierszem z wyłączoną wiązką, mm.
    pub overscan: f64,
}

/// Moc piksela: biały = 0, inaczej liniowo od `power_min` (jasny) do `power_max` (czarny).
pub fn pixel_power(v: u8, p: &RasterParams) -> f64 {
    if v == 255 {
        0.0
    } else {
        let k = (255.0 - v as f64) / 255.0;
        let pw = p.power_min + (p.power_max - p.power_min) * k;
        (pw * 1000.0).round() / 1000.0
    }
}

/// Moc piksela mapy głębi 16-bit: 65535 = bez wiązki, 0 = `power_max`.
pub fn depth_power(v: u16, p: &RasterParams) -> f64 {
    if v == u16::MAX {
        return 0.0;
    }
    let k = f64::from(u16::MAX - v) / 65535.0;
    let pw = p.power_min + (p.power_max - p.power_min) * k;
    (pw * 1e5).round() / 1e5
}

/// Ruchy skanowania bitmapy (wiersze od góry; puste wiersze pominięte).
pub fn bitmap_moves(b: &Bitmap, p: &RasterParams) -> Vec<Move> {
    let mut out = Vec::new();
    let mut forward = true;
    for row in 0..b.height {
        let powers: Vec<f64> = (0..b.width).map(|c| pixel_power(b.at(c, row), p)).collect();
        let Some(first) = powers.iter().position(|&w| w > 0.0) else {
            continue;
        };
        let last = powers.iter().rposition(|&w| w > 0.0).expect("niepusty");
        let y = b.center(0, row).y;
        let edge = |c: usize| b.origin.x + c as f64 * b.pixel;
        // przebiegi [od, do) pikseli o tej samej mocy
        let mut runs: Vec<(usize, usize, f64)> = Vec::new();
        let mut c = first;
        while c <= last {
            let w = powers[c];
            let mut e = c + 1;
            while e <= last && powers[e] == w {
                e += 1;
            }
            runs.push((c, e, w));
            c = e;
        }
        let (x0, x1) = (edge(first), edge(last + 1));
        let dir = if forward { 1.0 } else { -1.0 };
        let (start, end) = if forward { (x0, x1) } else { (x1, x0) };
        out.push(Move::Travel {
            to: Point::new(start - dir * p.overscan, y),
            lift: false,
        });
        if p.overscan > 0.0 {
            out.push(Move::Cut {
                to: Point::new(start, y),
                power: 0.0,
                speed: p.speed,
            });
        }
        let ordered: Vec<(usize, usize, f64)> = if forward {
            runs
        } else {
            runs.into_iter().rev().collect()
        };
        for (a, e, w) in ordered {
            let x = if forward { edge(e) } else { edge(a) };
            out.push(Move::Cut {
                to: Point::new(x, y),
                power: w,
                speed: p.speed,
            });
        }
        if p.overscan > 0.0 {
            out.push(Move::Cut {
                to: Point::new(end + dir * p.overscan, y),
                power: 0.0,
                speed: p.speed,
            });
        }
        if p.bidirectional {
            forward = !forward;
        }
    }
    out
}

/// Operacja rastrowa z bitmapy (tryb Image).
pub fn bitmap_op(layer: u8, label: &str, b: &Bitmap, p: &RasterParams, dynamic_power: bool) -> Op {
    Op {
        layer,
        label: label.into(),
        sublayer: 0,
        pass: 0,
        kind: OpKind::Raster,
        mode: LayerMode::Image,
        show: true,
        settings: OpSettings {
            speed: p.speed,
            power_max: p.power_max,
            power_min: p.power_min,
            power2_max: None,
            power2_min: None,
            dynamic_power,
            pwm_hz: None,
            pulse_ns: None,
            air_assist: false,
        },
        pause: None,
        delay_s: 0.0,
        z: 0.0,
        stage: None,
        objects: Vec::new(),
        moves: bitmap_moves(b, p),
    }
}

/// Najwięcej ruchów jednego obrazu.
pub const MAX_IMAGE_MOVES: usize = 20_000_000;

/// Ruchy wypalania obrazu: wiersze od góry, pod kątem siatki obrazu. `offset` to korekta
/// linii powrotnych (scan offset). `None` = ponad [`MAX_IMAGE_MOVES`] ruchów.
pub(crate) fn image_moves(r: &Raster, p: &RasterParams, offset: f64) -> Option<Vec<Move>> {
    let g = *r.grid();
    let rot = Affine::rotate(g.angle.to_radians());
    let powers: [f64; 256] = std::array::from_fn(|v| pixel_power(v as u8, p));
    let deep = r.is_deep();
    let mut out = Vec::new();
    let mut line = vec![255u8; r.cols() as usize];
    let mut line16 = vec![65535u16; if deep { r.cols() as usize } else { 0 }];
    // moc każdego piksela wiersza, %
    let mut watt = vec![0.0f64; r.cols() as usize];
    let mut runs: Vec<(usize, usize, f64)> = Vec::new();
    let mut forward = true;
    for row in 0..r.rows() {
        if deep {
            r.row16(row, &mut line16);
            for (w, &v) in watt.iter_mut().zip(&line16) {
                *w = depth_power(v, p);
            }
        } else {
            r.row(row, &mut line);
            for (w, &v) in watt.iter_mut().zip(&line) {
                *w = powers[usize::from(v)];
            }
        }
        let Some(first) = watt.iter().position(|&w| w > 0.0) else {
            continue;
        };
        let last = watt.iter().rposition(|&w| w > 0.0).unwrap_or(first);
        runs.clear();
        for (i, &w) in watt[first..=last].iter().enumerate() {
            match runs.last_mut() {
                Some((_, e, pw)) if *pw == w => *e = first + i + 1,
                _ => runs.push((first + i, first + i + 1, w)),
            }
        }
        let y = g.origin.y + (f64::from(r.rows() - row) - 0.5) * g.py;
        let shift = if forward { 0.0 } else { offset };
        let at = |c: usize, d: f64| rot * Point::new(g.origin.x + c as f64 * g.px + shift + d, y);
        let dir = if forward { 1.0 } else { -1.0 };
        let (start, end) = if forward {
            (first, last + 1)
        } else {
            (last + 1, first)
        };
        out.push(Move::Travel {
            to: at(start, -dir * p.overscan),
            lift: false,
        });
        let mut cut = |to: Point, power: f64| {
            out.push(Move::Cut {
                to,
                power,
                speed: p.speed,
            })
        };
        if p.overscan > 0.0 {
            cut(at(start, 0.0), 0.0);
        }
        if forward {
            for &(_, e, w) in &runs {
                cut(at(e, 0.0), w);
            }
        } else {
            for &(a, _, w) in runs.iter().rev() {
                cut(at(a, 0.0), w);
            }
        }
        if p.overscan > 0.0 {
            cut(at(end, dir * p.overscan), 0.0);
        }
        if out.len() > MAX_IMAGE_MOVES {
            return None;
        }
        if p.bidirectional {
            forward = !forward;
        }
    }
    Some(out)
}
