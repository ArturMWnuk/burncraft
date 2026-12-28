//! Pliki obrazów: rozpoznanie, limity, rozdzielczość, osadzanie i zapis (ADR 0017 §2, §3).

use std::io::Cursor;
use std::sync::Arc;

use image::metadata::Orientation;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::decoded::{Decoded, Samples};
use crate::ImageError;

/// Najwięcej pikseli w obrazie.
pub const MAX_PIXELS: u64 = 500_000_000;
/// Najdłuższy bok obrazu, px.
pub const MAX_SIDE: u32 = 65_535;
const MAX_FILE: usize = 1 << 30;
const MAX_ALLOC: u64 = 4 << 30;

/// Obraz gotowy do osadzenia w projekcie.
#[derive(Debug, Clone)]
pub struct Embedded {
    /// PNG albo TIFF 16-bit.
    pub data: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
    pub bits: u8,
    /// Rozdzielczość z pliku w poziomie i pionie.
    pub dpi: Option<[f64; 2]>,
    pub warnings: Vec<String>,
}

fn broken(e: image::ImageError) -> ImageError {
    match e {
        image::ImageError::Unsupported(e) => ImageError::Unsupported(e.to_string()),
        image::ImageError::Limits(e) => ImageError::TooLarge(e.to_string()),
        e => ImageError::Broken(e.to_string()),
    }
}

pub(crate) fn format_of(bytes: &[u8]) -> Result<ImageFormat, ImageError> {
    match image::guess_format(bytes) {
        Ok(
            f @ (ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Bmp
            | ImageFormat::Gif
            | ImageFormat::Tiff
            | ImageFormat::WebP),
        ) => Ok(f),
        _ => Err(ImageError::Unsupported(
            "obsługiwane są PNG, JPG, BMP, GIF, TIFF, WebP i HEIC".into(),
        )),
    }
}

/// Dekoduje plik z limitami; stosuje orientację z EXIF.
fn read(bytes: &[u8], max_pixels: u64) -> Result<(DynamicImage, Orientation), ImageError> {
    if bytes.len() > MAX_FILE {
        return Err(ImageError::TooLarge("plik ma ponad 1 GB".into()));
    }
    let mut r = ImageReader::with_format(Cursor::new(bytes), format_of(bytes)?);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    r.limits(limits);
    let mut dec = r.into_decoder().map_err(broken)?;
    let (w, h) = dec.dimensions();
    if w == 0 || h == 0 {
        return Err(ImageError::Broken("pusty obraz".into()));
    }
    if w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > max_pixels {
        return Err(ImageError::TooLarge(format!(
            "{w} × {h} px; limit to {} MPix i bok {MAX_SIDE} px",
            max_pixels / 1_000_000
        )));
    }
    let o = dec.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).map_err(broken)?;
    img.apply_orientation(o);
    Ok((img, o))
}

fn is_16bit(img: &DynamicImage) -> bool {
    img.color().bytes_per_pixel() / img.color().channel_count() > 1
}

/// Przygotowuje plik do osadzenia: PNG bajt w bajt, pozostałe formaty jako PNG albo
/// (16 bitów) TIFF.
/// HEIC dekoduje kodek systemu.
pub fn embed(bytes: &[u8]) -> Result<Embedded, ImageError> {
    if crate::heic::is_heic(bytes) {
        if bytes.len() > MAX_FILE {
            return Err(ImageError::TooLarge("plik ma ponad 1 GB".into()));
        }
        return embed_limited(&crate::heic::to_png(bytes)?, MAX_PIXELS);
    }
    embed_limited(bytes, MAX_PIXELS)
}

/// Jak [`embed`], z własnym limitem pikseli (fuzzing).
pub fn embed_limited(bytes: &[u8], max_pixels: u64) -> Result<Embedded, ImageError> {
    let format = format_of(bytes)?;
    let (img, orientation) = read(bytes, max_pixels)?;
    let mut warnings = Vec::new();
    if format == ImageFormat::Gif && gif_animated(bytes) {
        warnings.push("animowany GIF: użyto pierwszej klatki".to_string());
    }
    let deep = is_16bit(&img);
    let data: Arc<[u8]> = if format == ImageFormat::Png {
        bytes.into()
    } else {
        let mut out = Cursor::new(Vec::new());
        if deep {
            // TIFF nie ma wariantu zmiennoprzecinkowego w innych programach graficznych
            let img = match img {
                DynamicImage::ImageRgb32F(_) => DynamicImage::ImageRgb16(img.to_rgb16()),
                DynamicImage::ImageRgba32F(_) => DynamicImage::ImageRgba16(img.to_rgba16()),
                DynamicImage::ImageLumaA16(_) => DynamicImage::ImageRgba16(img.to_rgba16()),
                i => i,
            };
            img.write_to(&mut out, ImageFormat::Tiff).map_err(broken)?;
        } else {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            let enc =
                PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive);
            img.write_with_encoder(enc).map_err(broken)?;
        }
        out.into_inner().into()
    };
    let (width, height) = image_size(&data, &orientation, format, bytes)?;
    let turned = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let dpi = resolution(bytes, format).map(|d| if turned { [d[1], d[0]] } else { d });
    Ok(Embedded {
        data,
        width,
        height,
        bits: if deep { 16 } else { 8 },
        dpi,
        warnings,
    })
}

/// Rozmiar po orientacji, bez ponownego dekodowania pikseli.
fn image_size(
    data: &[u8],
    o: &Orientation,
    format: ImageFormat,
    original: &[u8],
) -> Result<(u32, u32), ImageError> {
    let dims = |b: &[u8]| {
        ImageReader::with_format(Cursor::new(b), format_of(b)?)
            .into_dimensions()
            .map_err(broken)
    };
    if format != ImageFormat::Png {
        return dims(data);
    }
    let (w, h) = dims(original)?;
    Ok(match o {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (h, w),
        _ => (w, h),
    })
}

fn gif_animated(bytes: &[u8]) -> bool {
    image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .is_ok_and(|d| d.into_frames().take(2).count() > 1)
}

/// Dekoduje obraz do skali szarości z piramidą.
pub fn decode(bytes: &[u8]) -> Result<Decoded, ImageError> {
    let (img, _) = read(bytes, MAX_PIXELS)?;
    let (w, h) = (img.width(), img.height());
    let px = if is_16bit(&img) {
        Samples::U16(if img.color().has_alpha() {
            let a = img.into_luma_alpha16().into_raw();
            a.as_chunks::<2>()
                .0
                .iter()
                .map(|p| {
                    let (l, a) = (u32::from(p[0]), u32::from(p[1]));
                    (65535 - ((65535 - l) * a + 32767) / 65535) as u16
                })
                .collect()
        } else {
            img.into_luma16().into_raw()
        })
    } else {
        Samples::U8(if img.color().has_alpha() {
            let a = img.into_luma_alpha8().into_raw();
            a.as_chunks::<2>()
                .0
                .iter()
                .map(|p| {
                    let (l, a) = (u32::from(p[0]), u32::from(p[1]));
                    (255 - ((255 - l) * a + 127) / 255) as u8
                })
                .collect()
        } else {
            img.into_luma8().into_raw()
        })
    };
    Ok(Decoded::new(w, h, px))
}

/// Próbki 8-bit: 1 (szary) albo 3 (RGB) kanały, wiersze od góry.
#[derive(Debug, Clone)]
pub struct Samples8 {
    pub w: u32,
    pub h: u32,
    pub channels: u8,
    pub px: Vec<u8>,
}

/// Dekoduje obraz do 8 bitów; przezroczystość jest pomijana.
pub fn samples(bytes: &[u8]) -> Result<Samples8, ImageError> {
    let (img, _) = read(bytes, MAX_PIXELS)?;
    let (w, h) = (img.width(), img.height());
    let (channels, px) = if img.color().has_color() {
        (3, img.into_rgb8().into_raw())
    } else {
        (1, img.into_luma8().into_raw())
    };
    Ok(Samples8 { w, h, channels, px })
}

fn write_png(
    px: &[u8],
    w: u32,
    h: u32,
    color: image::ExtendedColorType,
) -> Result<Vec<u8>, ImageError> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
        .write_image(px, w, h, color)
        .map_err(broken)?;
    Ok(out)
}

/// PNG 8-bit z próbek: 1 = szary, 3 = RGB, 4 = RGB z alfą.
pub fn png_raw(px: &[u8], w: u32, h: u32, channels: u8) -> Result<Vec<u8>, ImageError> {
    let color = match channels {
        1 => image::ExtendedColorType::L8,
        3 => image::ExtendedColorType::Rgb8,
        4 => image::ExtendedColorType::Rgba8,
        _ => return Err(ImageError::Invalid("kanały: 1, 3 albo 4".into())),
    };
    if w == 0 || h == 0 || px.len() as u64 != u64::from(w) * u64::from(h) * u64::from(channels) {
        return Err(ImageError::Invalid("zły rozmiar bitmapy".into()));
    }
    write_png(px, w, h, color)
}

/// PNG 16-bit w skali szarości.
pub fn png_gray16(px: &[u16], w: u32, h: u32) -> Result<Vec<u8>, ImageError> {
    if w == 0 || h == 0 || px.len() as u64 != u64::from(w) * u64::from(h) {
        return Err(ImageError::Invalid("zły rozmiar bitmapy".into()));
    }
    let b: Vec<u8> = px.iter().flat_map(|v| v.to_ne_bytes()).collect();
    write_png(&b, w, h, image::ExtendedColorType::L16)
}

/// PNG z obrazu, którego krycie jest mnożone przez `mask` (0 = przezroczysty).
pub fn cut_out(bytes: &[u8], mask: &[u8]) -> Result<Vec<u8>, ImageError> {
    let (img, _) = read(bytes, MAX_PIXELS)?;
    if mask.len() as u64 != u64::from(img.width()) * u64::from(img.height()) {
        return Err(ImageError::Invalid("zły rozmiar maski".into()));
    }
    let mut out = Cursor::new(Vec::new());
    let img = if is_16bit(&img) {
        let mut i = img.into_rgba16();
        for (p, m) in i.pixels_mut().zip(mask) {
            p.0[3] = ((u32::from(p.0[3]) * u32::from(*m) + 127) / 255) as u16;
        }
        DynamicImage::ImageRgba16(i)
    } else {
        let mut i = img.into_rgba8();
        for (p, m) in i.pixels_mut().zip(mask) {
            p.0[3] = ((u32::from(p.0[3]) * u32::from(*m) + 127) / 255) as u8;
        }
        DynamicImage::ImageRgba8(i)
    };
    img.write_to(&mut out, ImageFormat::Png).map_err(broken)?;
    Ok(out.into_inner())
}

// ---------- rozdzielczość ----------

fn resolution(b: &[u8], f: ImageFormat) -> Option<[f64; 2]> {
    let d = match f {
        ImageFormat::Png => png_dpi(b),
        ImageFormat::Jpeg => jpeg_dpi(b),
        ImageFormat::Bmp => {
            let n = |i: usize| Some(i32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
            Some([f64::from(n(38)?) * 0.0254, f64::from(n(42)?) * 0.0254])
        }
        ImageFormat::Tiff => tiff_dpi(b),
        _ => None,
    }?;
    d.iter().all(|v| (1.0..=100_000.0).contains(v)).then_some(d)
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn png_dpi(b: &[u8]) -> Option<[f64; 2]> {
    let mut i = 8usize;
    loop {
        let len = be32(b, i)? as usize;
        match b.get(i + 4..i + 8)? {
            b"pHYs" if len == 9 && b.get(i + 16) == Some(&1) => {
                return Some([
                    f64::from(be32(b, i + 8)?) * 0.0254,
                    f64::from(be32(b, i + 12)?) * 0.0254,
                ]);
            }
            b"IDAT" | b"IEND" => return None,
            _ => i = i.checked_add(len)?.checked_add(12)?,
        }
    }
}

fn jpeg_dpi(b: &[u8]) -> Option<[f64; 2]> {
    if b.get(2..4)? != [0xFF, 0xE0] || b.get(6..11)? != b"JFIF\0" {
        return None;
    }
    let n = |i: usize| Some(f64::from(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?])));
    let k = match b.get(13)? {
        1 => 1.0,
        2 => 2.54,
        _ => return None,
    };
    Some([n(14)? * k, n(16)? * k])
}

fn tiff_dpi(b: &[u8]) -> Option<[f64; 2]> {
    let le = b.starts_with(b"II");
    let u16_at = |i: usize| {
        let v = [*b.get(i)?, *b.get(i + 1)?];
        Some(if le {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    };
    let u32_at = |i: usize| {
        let v: [u8; 4] = b.get(i..i.checked_add(4)?)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        })
    };
    let ifd = u32_at(4)? as usize;
    let (mut x, mut y, mut unit) = (None, None, 2);
    for k in 0..usize::from(u16_at(ifd)?) {
        let e = ifd + 2 + 12 * k;
        let ratio = || {
            let p = u32_at(e + 8)? as usize;
            let (n, d) = (u32_at(p)?, u32_at(p + 4)?);
            (d > 0).then(|| f64::from(n) / f64::from(d))
        };
        match u16_at(e)? {
            282 => x = ratio(),
            283 => y = ratio(),
            296 => unit = u16_at(e + 8)?,
            _ => {}
        }
    }
    let k = match unit {
        2 => 1.0,
        3 => 2.54,
        _ => return None,
    };
    Some([x? * k, y? * k])
}

// ---------- zapis ----------

/// Format eksportu przetworzonej bitmapy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutFormat {
    Png,
    Jpeg,
    Bmp,
    Tiff,
}

impl OutFormat {
    pub fn from_ext(ext: &str) -> Option<OutFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "png" => Some(OutFormat::Png),
            "jpg" | "jpeg" => Some(OutFormat::Jpeg),
            "bmp" => Some(OutFormat::Bmp),
            "tif" | "tiff" => Some(OutFormat::Tiff),
            _ => None,
        }
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = u32::MAX;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 == 1 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// Zapisuje bitmapę 8-bit w skali szarości z rozdzielczością w pliku.
pub fn encode(px: &[u8], w: u32, h: u32, dpi: f64, f: OutFormat) -> Result<Vec<u8>, ImageError> {
    if w == 0 || h == 0 || px.len() != w as usize * h as usize {
        return Err(ImageError::Invalid("zły rozmiar bitmapy".into()));
    }
    let color = image::ExtendedColorType::L8;
    let ppm = (dpi / 0.0254).round() as u32;
    let mut out = Vec::new();
    use image::ImageEncoder;
    match f {
        OutFormat::Png => {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive)
                .write_image(px, w, h, color)
                .map_err(broken)?;
            // pHYs zaraz za IHDR (sygnatura 8 B + chunk 25 B)
            let mut chunk = b"pHYs".to_vec();
            chunk.extend(ppm.to_be_bytes());
            chunk.extend(ppm.to_be_bytes());
            chunk.push(1);
            let crc = crc32(&chunk);
            let mut all = 9u32.to_be_bytes().to_vec();
            all.extend(chunk);
            all.extend(crc.to_be_bytes());
            out.splice(33..33, all);
        }
        OutFormat::Jpeg => {
            use image::codecs::jpeg::{JpegEncoder, PixelDensity};
            let mut e = JpegEncoder::new_with_quality(&mut out, 95);
            e.set_pixel_density(PixelDensity::dpi(dpi.round().clamp(1.0, 65535.0) as u16));
            e.write_image(px, w, h, color).map_err(broken)?;
        }
        OutFormat::Bmp => {
            image::codecs::bmp::BmpEncoder::new(&mut out)
                .write_image(px, w, h, color)
                .map_err(broken)?;
            out[38..42].copy_from_slice(&ppm.to_le_bytes());
            out[42..46].copy_from_slice(&ppm.to_le_bytes());
        }
        OutFormat::Tiff => out = tiff(px, w, h, dpi),
    }
    Ok(out)
}

/// TIFF 8-bit bez kompresji: jeden pasek, rozdzielczość w calach.
fn tiff(px: &[u8], w: u32, h: u32, dpi: f64) -> Vec<u8> {
    let ifd = 8 + px.len() + px.len() % 2;
    let tags: [(u16, u16, u32); 12] = [
        (256, 4, w),
        (257, 4, h),
        (258, 3, 8),
        (259, 3, 1),
        (262, 3, 1),
        (273, 4, 8),
        (277, 3, 1),
        (278, 4, h),
        (279, 4, px.len() as u32),
        (282, 5, ifd as u32 + 2 + 12 * 12 + 4),
        (283, 5, ifd as u32 + 2 + 12 * 12 + 4),
        (296, 3, 2),
    ];
    let mut b = Vec::with_capacity(ifd + 256);
    b.extend(b"II*\0");
    b.extend((ifd as u32).to_le_bytes());
    b.extend(px);
    b.resize(ifd, 0);
    b.extend((tags.len() as u16).to_le_bytes());
    for (tag, ty, v) in tags {
        b.extend(tag.to_le_bytes());
        b.extend(ty.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b.extend(0u32.to_le_bytes());
    b.extend(((dpi * 1000.0).round() as u32).to_le_bytes());
    b.extend(1000u32.to_le_bytes());
    b
}
