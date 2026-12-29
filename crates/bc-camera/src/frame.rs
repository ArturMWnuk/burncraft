//! Klatki kamer: surowe dane ze źródła i zdekodowany obraz RGB.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, ImageReader, Limits};

use crate::CameraError;

/// Najdłuższy bok obrazu z kamery.
pub const MAX_SIDE: u32 = 16_384;
/// Największa klatka w pliku lub ze strumienia, bajty.
pub const MAX_BYTES: usize = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels {
    /// Plik JPEG, PNG, BMP…; rozmiar podaje sam plik.
    Encoded,
    Rgb,
    Bgr,
    Gray,
    Yuyv,
    Nv12,
}

/// Klatka tak, jak przyszła ze źródła: dekodowana dopiero, gdy jest potrzebna.
#[derive(Debug, Clone, PartialEq)]
pub struct Raw {
    pub w: u32,
    pub h: u32,
    pub pixels: Pixels,
    pub data: Vec<u8>,
}

/// Obraz RGB, 8 bitów, wierszami od góry.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
}

/// Obraz w odcieniach szarości.
#[derive(Debug, Clone, PartialEq)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

fn broken(m: impl std::fmt::Display) -> CameraError {
    CameraError::Image(m.to_string())
}

fn yuv(y: u8, u: u8, v: u8) -> [u8; 3] {
    // BT.601, zakres 16–235
    let (y, u, v) = (
        1.164 * (f32::from(y) - 16.0),
        f32::from(u) - 128.0,
        f32::from(v) - 128.0,
    );
    [
        (y + 1.596 * v) as u8,
        (y - 0.392 * u - 0.813 * v) as u8,
        (y + 2.017 * u) as u8,
    ]
}

impl Raw {
    pub fn encoded(data: Vec<u8>) -> Raw {
        Raw {
            w: 0,
            h: 0,
            pixels: Pixels::Encoded,
            data,
        }
    }

    pub fn frame(&self) -> Result<Frame, CameraError> {
        if self.pixels == Pixels::Encoded {
            return Frame::decode(&self.data);
        }
        let (w, h) = (self.w as usize, self.h as usize);
        if w == 0 || h == 0 || self.w > MAX_SIDE || self.h > MAX_SIDE {
            return Err(broken("zły rozmiar klatki"));
        }
        let need = match self.pixels {
            Pixels::Rgb | Pixels::Bgr => w * h * 3,
            Pixels::Gray => w * h,
            Pixels::Yuyv => w.div_ceil(2) * 4 * h,
            Pixels::Nv12 => w * h + w.div_ceil(2) * 2 * h.div_ceil(2),
            Pixels::Encoded => 0,
        };
        let d = &self.data;
        if d.len() < need {
            return Err(broken("niepełna klatka"));
        }
        let rgb = match self.pixels {
            Pixels::Rgb | Pixels::Encoded => d[..need].to_vec(),
            Pixels::Bgr => d[..need]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|c| [c[2], c[1], c[0]])
                .collect(),
            Pixels::Gray => d[..need].iter().flat_map(|v| [*v; 3]).collect(),
            Pixels::Yuyv => {
                let row = w.div_ceil(2) * 4;
                (0..w * h)
                    .flat_map(|i| {
                        let (x, y) = (i % w, i / w);
                        let c = &d[y * row + x / 2 * 4..][..4];
                        yuv(c[x % 2 * 2], c[1], c[3])
                    })
                    .collect()
            }
            Pixels::Nv12 => {
                let row = w.div_ceil(2) * 2;
                (0..w * h)
                    .flat_map(|i| {
                        let (x, y) = (i % w, i / w);
                        let c = &d[w * h + y / 2 * row + x / 2 * 2..][..2];
                        yuv(d[i], c[0], c[1])
                    })
                    .collect()
            }
        };
        Ok(Frame {
            w: self.w,
            h: self.h,
            rgb,
        })
    }

    /// Rozmiar bez dekodowania całego obrazu.
    pub fn size(&self) -> Result<[u32; 2], CameraError> {
        if self.pixels != Pixels::Encoded {
            return Ok([self.w, self.h]);
        }
        let (w, h) = ImageReader::new(Cursor::new(&self.data))
            .with_guessed_format()
            .map_err(broken)?
            .into_dimensions()
            .map_err(broken)?;
        Ok([w, h])
    }
}

impl Frame {
    /// Dekoduje plik obrazu z limitem rozmiaru.
    pub fn decode(data: &[u8]) -> Result<Frame, CameraError> {
        if data.len() > MAX_BYTES {
            return Err(broken("plik większy niż 64 MB"));
        }
        let mut r = ImageReader::new(Cursor::new(data))
            .with_guessed_format()
            .map_err(broken)?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(512 << 20);
        r.limits(limits);
        let i = r.decode().map_err(broken)?.into_rgb8();
        Ok(Frame {
            w: i.width(),
            h: i.height(),
            rgb: i.into_raw(),
        })
    }

    pub fn gray(&self) -> Gray {
        Gray {
            w: self.w as usize,
            h: self.h as usize,
            px: self
                .rgb
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| {
                    ((u32::from(c[0]) * 77 + u32::from(c[1]) * 150 + u32::from(c[2]) * 29) >> 8)
                        as u8
                })
                .collect(),
        }
    }

    /// Kolor w punkcie obrazu (środek lewego górnego piksela to 0,5; 0,5); poza kadrem `None`.
    pub fn sample(&self, x: f64, y: f64) -> Option<[f32; 3]> {
        let (w, h) = (self.w as usize, self.h as usize);
        if !(x >= 0.0 && y >= 0.0 && x <= w as f64 && y <= h as f64) {
            return None;
        }
        let (x, y) = ((x - 0.5).max(0.0), (y - 0.5).max(0.0));
        let (x0, y0) = ((x as usize).min(w - 1), (y as usize).min(h - 1));
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let at = |x: usize, y: usize, k: usize| f32::from(self.rgb[(y * w + x) * 3 + k]);
        Some(std::array::from_fn(|k| {
            let a = at(x0, y0, k) * (1.0 - fx) + at(x1, y0, k) * fx;
            let b = at(x0, y1, k) * (1.0 - fx) + at(x1, y1, k) * fx;
            a * (1.0 - fy) + b * fy
        }))
    }

    /// Obraz o dłuższym boku najwyżej `side` (średnia z pól pikseli).
    pub fn shrink(&self, side: u32) -> Frame {
        let long = self.w.max(self.h);
        if long <= side || side == 0 {
            return self.clone();
        }
        let s = f64::from(side) / f64::from(long);
        let size = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
        let (w, h) = (size(self.w), size(self.h));
        let span = |i: u32, n: u32, m: u32| {
            let a = (u64::from(i) * u64::from(m) / u64::from(n)) as usize;
            let b = (u64::from(i + 1) * u64::from(m) / u64::from(n)) as usize;
            a..b.max(a + 1)
        };
        let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
        for y in 0..h {
            for x in 0..w {
                let mut s = [0u32; 3];
                let mut n = 0;
                for sy in span(y, h, self.h) {
                    for sx in span(x, w, self.w) {
                        let i = (sy * self.w as usize + sx) * 3;
                        for (s, v) in s.iter_mut().zip(&self.rgb[i..i + 3]) {
                            *s += u32::from(*v);
                        }
                        n += 1;
                    }
                }
                rgb.extend(s.map(|v| (v / n) as u8));
            }
        }
        Frame { w, h, rgb }
    }

    pub fn png(&self) -> Result<Vec<u8>, CameraError> {
        encode_png(&self.rgb, self.w, self.h, false)
    }

    pub fn jpeg(&self, quality: u8) -> Result<Vec<u8>, CameraError> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality)
            .write_image(&self.rgb, self.w, self.h, ExtendedColorType::Rgb8)
            .map_err(broken)?;
        Ok(out)
    }
}

pub(crate) fn encode_png(px: &[u8], w: u32, h: u32, alpha: bool) -> Result<Vec<u8>, CameraError> {
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(
            px,
            w,
            h,
            if alpha {
                ExtendedColorType::Rgba8
            } else {
                ExtendedColorType::Rgb8
            },
        )
        .map_err(broken)?;
    Ok(out)
}
