//! Obrazy PDF → PNG z kanałem alfa.

use lopdf::{Dictionary, Document, Object, Stream};

use super::color::Space;

/// Najwięcej pikseli jednego obrazu.
pub(super) const MAX_PIXELS: usize = 100_000_000;

pub(super) enum Failure {
    /// Kompresja, której program nie czyta (np. JPEG 2000).
    Filter(String),
    Broken,
}

/// Próbki: 1 (szary), 3 (RGB) kanały 8-bit albo szary 16-bit.
enum Px {
    Gray(Vec<u8>),
    Rgb(Vec<u8>),
    Gray16(Vec<u16>),
}

struct Plane {
    w: usize,
    h: usize,
    px: Px,
}

fn get<'a>(doc: &'a Document, d: &'a Dictionary, long: &[u8], short: &[u8]) -> Option<&'a Object> {
    d.get_deref(long, doc)
        .or_else(|_| d.get_deref(short, doc))
        .ok()
}

fn size(doc: &Document, d: &Dictionary) -> Option<(usize, usize)> {
    let n = |l: &[u8], s: &[u8]| {
        usize::try_from(get(doc, d, l, s)?.as_i64().ok()?)
            .ok()
            .filter(|n| (1..=65_535).contains(n))
    };
    let (w, h) = (n(b"Width", b"W")?, n(b"Height", b"H")?);
    (w * h <= MAX_PIXELS).then_some((w, h))
}

enum Data {
    /// Plik JPEG.
    Jpeg(Vec<u8>),
    Raw(Vec<u8>),
}

/// Rozpakowuje strumień; JPEG zostaje plikiem.
fn data(doc: &Document, s: &Stream) -> Result<Data, Failure> {
    let names: Vec<Vec<u8>> = match get(doc, &s.dict, b"Filter", b"F") {
        Some(Object::Name(n)) => vec![n.clone()],
        Some(Object::Array(a)) => a
            .iter()
            .filter_map(|o| Some(doc.dereference(o).ok()?.1.as_name().ok()?.to_vec()))
            .collect(),
        _ => Vec::new(),
    };
    let unknown = names.iter().find(|n| {
        matches!(
            n.as_slice(),
            b"JPXDecode" | b"CCITTFaxDecode" | b"CCF" | b"JBIG2Decode"
        )
    });
    if let Some(n) = unknown {
        return Err(Failure::Filter(String::from_utf8_lossy(n).into_owned()));
    }
    let jpeg = matches!(names.last().map(Vec::as_slice), Some(b"DCTDecode" | b"DCT"));
    let mut dict = Dictionary::new();
    let before = &names[..names.len() - usize::from(jpeg)];
    if !before.is_empty() {
        dict.set(
            "Filter",
            Object::Array(before.iter().map(|n| Object::Name(n.clone())).collect()),
        );
        // parametry muszą być w tym samym słowniku, bez odwołań
        match get(doc, &s.dict, b"DecodeParms", b"DP") {
            Some(Object::Dictionary(d)) => {
                dict.set("DecodeParms", Object::Array(vec![flat(doc, d)]));
            }
            Some(Object::Array(a)) => {
                let v = a
                    .iter()
                    .map(|o| match doc.dereference(o) {
                        Ok((_, Object::Dictionary(d))) => flat(doc, d),
                        _ => Object::Null,
                    })
                    .collect();
                dict.set("DecodeParms", Object::Array(v));
            }
            _ => {}
        }
    }
    let raw = if before.is_empty() {
        s.content.clone()
    } else {
        Stream::new(dict, s.content.clone())
            .decompressed_content_with_limit(MAX_PIXELS * 8)
            .map_err(|_| Failure::Broken)?
    };
    Ok(if jpeg {
        Data::Jpeg(raw)
    } else {
        Data::Raw(raw)
    })
}

fn flat(doc: &Document, d: &Dictionary) -> Object {
    let mut out = Dictionary::new();
    for (k, v) in d {
        if let Ok((_, v)) = doc.dereference(v) {
            out.set(k.clone(), v.clone());
        }
    }
    Object::Dictionary(out)
}

/// Próbka `i` wiersza `row` o `bits` bitach.
#[inline]
fn sample(row: &[u8], i: usize, bits: u8) -> u16 {
    match bits {
        8 => u16::from(row[i]),
        16 => u16::from_be_bytes([row[2 * i], row[2 * i + 1]]),
        b => {
            let b = usize::from(b);
            let shift = 8 - b - (i * b) % 8;
            u16::from(row[i * b / 8] >> shift) & ((1 << b) - 1)
        }
    }
}

/// Wiersze próbek dopełnione do pełnych bajtów; za krótkie dane kończą się zerami.
fn rows(mut raw: Vec<u8>, stride: usize, h: usize) -> Vec<u8> {
    raw.resize(stride * h, 0);
    raw
}

fn plane(doc: &Document, res: Option<&Dictionary>, s: &Stream) -> Result<Plane, Failure> {
    let (w, h) = size(doc, &s.dict).ok_or(Failure::Broken)?;
    let ranges = get(doc, &s.dict, b"Decode", b"D").map(|o| super::color::nums(doc, o));
    let raw = match data(doc, s)? {
        Data::Raw(r) => r,
        Data::Jpeg(j) => {
            let i = bc_image::samples(&j).map_err(|_| Failure::Broken)?;
            let mut px = i.px;
            if ranges.is_some_and(|r| r.len() >= 2 && r[0] > r[1]) {
                px.iter_mut().for_each(|v| *v = 255 - *v);
            }
            return Ok(Plane {
                w: i.w as usize,
                h: i.h as usize,
                px: if i.channels == 1 {
                    Px::Gray(px)
                } else {
                    Px::Rgb(px)
                },
            });
        }
    };
    let bits = get(doc, &s.dict, b"BitsPerComponent", b"BPC")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(8);
    let bits = u8::try_from(bits)
        .ok()
        .filter(|b| matches!(b, 1 | 2 | 4 | 8 | 16))
        .ok_or(Failure::Broken)?;
    let cs = get(doc, &s.dict, b"ColorSpace", b"CS")
        .and_then(|o| Space::read(doc, res, o))
        .unwrap_or(Space::Gray);
    let n = cs.n();
    if n == 0 {
        return Err(Failure::Broken);
    }
    let stride = (w * n * usize::from(bits)).div_ceil(8);
    let raw = rows(raw, stride, h);
    let top = f64::from((1u32 << bits) - 1);
    let decode: Vec<[f64; 2]> = match &ranges {
        Some(r) if r.len() >= 2 * n => r
            .as_chunks::<2>()
            .0
            .iter()
            .take(n)
            .map(|c| [c[0], c[1]])
            .collect(),
        _ => cs.decode(bits),
    };
    let value =
        |v: u16, c: usize| decode[c][0] + f64::from(v) / top * (decode[c][1] - decode[c][0]);
    if matches!(cs, Space::Gray) && bits == 16 {
        let px = raw
            .chunks_exact(stride)
            .flat_map(|r| (0..w).map(move |x| sample(r, x, 16)))
            .map(|v| (value(v, 0).clamp(0.0, 1.0) * 65535.0).round() as u16)
            .collect();
        return Ok(Plane {
            w,
            h,
            px: Px::Gray16(px),
        });
    }
    if n == 1 {
        // jedna składowa: tablica kolorów zamiast liczenia każdego piksela
        let shift = bits.saturating_sub(8);
        let table: Vec<[u8; 3]> = (0..=(top as u32 >> shift))
            .map(|v| cs.rgb(&[value((v << shift) as u16, 0)]))
            .collect();
        let pick = |r: &[u8], x: usize| table[usize::from(sample(r, x, bits) >> shift)];
        let gray = table.iter().all(|c| c[0] == c[1] && c[1] == c[2]);
        let mut px = Vec::with_capacity(w * h * if gray { 1 } else { 3 });
        for r in raw.chunks_exact(stride) {
            for x in 0..w {
                let c = pick(r, x);
                px.extend_from_slice(if gray { &c[..1] } else { &c });
            }
        }
        return Ok(Plane {
            w,
            h,
            px: if gray { Px::Gray(px) } else { Px::Rgb(px) },
        });
    }
    let mut px = Vec::with_capacity(w * h * 3);
    let mut c = vec![0.0; n];
    for r in raw.chunks_exact(stride) {
        for x in 0..w {
            for (k, c) in c.iter_mut().enumerate() {
                *c = value(sample(r, x * n + k, bits), k);
            }
            px.extend(cs.rgb(&c));
        }
    }
    Ok(Plane {
        w,
        h,
        px: Px::Rgb(px),
    })
}

/// Maska 1-bit: `true` = maluj.
fn stencil(doc: &Document, s: &Stream) -> Result<(usize, usize, Vec<u8>), Failure> {
    let (w, h) = size(doc, &s.dict).ok_or(Failure::Broken)?;
    let Data::Raw(raw) = data(doc, s)? else {
        return Err(Failure::Broken);
    };
    let inverted = get(doc, &s.dict, b"Decode", b"D")
        .map(|o| super::color::nums(doc, o))
        .is_some_and(|d| d.first() == Some(&1.0));
    let stride = w.div_ceil(8);
    let raw = rows(raw, stride, h);
    let on = u16::from(inverted);
    let a = raw
        .chunks_exact(stride)
        .flat_map(|r| (0..w).map(move |x| if sample(r, x, 1) == on { 255 } else { 0 }))
        .collect();
    Ok((w, h, a))
}

/// Kanał alfa obrazu: maska miękka, maska 1-bit albo klucz koloru.
fn alpha(doc: &Document, s: &Stream) -> Result<Option<(usize, usize, Vec<u8>)>, Failure> {
    if let Ok(Object::Stream(m)) = s.dict.get_deref(b"SMask", doc) {
        let p = plane(doc, None, m)?;
        let a = match p.px {
            Px::Gray(v) => v,
            Px::Rgb(v) => v.as_chunks::<3>().0.iter().map(|c| c[0]).collect(),
            Px::Gray16(v) => v.iter().map(|v| (v >> 8) as u8).collect(),
        };
        return Ok(Some((p.w, p.h, a)));
    }
    match s.dict.get_deref(b"Mask", doc) {
        Ok(Object::Stream(m)) => stencil(doc, m).map(Some),
        Ok(o @ Object::Array(_)) => {
            let key = super::color::nums(doc, o);
            Ok(color_key(doc, s, &key))
        }
        _ => Ok(None),
    }
}

/// Piksele o próbkach w zakresie klucza są przezroczyste.
fn color_key(doc: &Document, s: &Stream, key: &[f64]) -> Option<(usize, usize, Vec<u8>)> {
    let (w, h) = size(doc, &s.dict)?;
    let Ok(Data::Raw(raw)) = data(doc, s) else {
        return None;
    };
    let bits = s.dict.get_deref(b"BitsPerComponent", doc).ok()?;
    let bits = u8::try_from(bits.as_i64().ok()?)
        .ok()
        .filter(|b| matches!(b, 1 | 2 | 4 | 8 | 16))?;
    let n = key.len() / 2;
    if n == 0 || n > 32 {
        return None;
    }
    let stride = (w * n * usize::from(bits)).div_ceil(8);
    let raw = rows(raw, stride, h);
    let mut a = Vec::with_capacity(w * h);
    for r in raw.chunks_exact(stride) {
        for x in 0..w {
            let hit = (0..n).all(|k| {
                let v = f64::from(sample(r, x * n + k, bits));
                v >= key[2 * k] && v <= key[2 * k + 1]
            });
            a.push(if hit { 0 } else { 255 });
        }
    }
    Some((w, h, a))
}

/// Obraz jako PNG. `fill` maluje maski obrazowe, `opacity` to przezroczystość stanu grafiki.
pub(super) fn png(
    doc: &Document,
    res: Option<&Dictionary>,
    s: &Stream,
    fill: [u8; 3],
    opacity: f64,
) -> Result<Vec<u8>, Failure> {
    let is_mask =
        get(doc, &s.dict, b"ImageMask", b"IM").is_some_and(|o| *o == Object::Boolean(true));
    let (color, mask) = if is_mask {
        let m = stencil(doc, s)?;
        let one = Plane {
            w: 1,
            h: 1,
            px: Px::Rgb(fill.to_vec()),
        };
        (one, Some(m))
    } else {
        (plane(doc, res, s)?, alpha(doc, s)?)
    };
    let done = |r: Result<Vec<u8>, bc_image::ImageError>| r.map_err(|_| Failure::Broken);
    let (cw, ch) = (color.w, color.h);
    if mask.is_none() && opacity >= 1.0 {
        let (w, h) = (cw as u32, ch as u32);
        return done(match &color.px {
            Px::Gray(v) => bc_image::png_raw(v, w, h, 1),
            Px::Rgb(v) => bc_image::png_raw(v, w, h, 3),
            Px::Gray16(v) => bc_image::png_gray16(v, w, h),
        });
    }
    let (mw, mh, a) = mask.unwrap_or((1, 1, vec![255]));
    let (w, h) = (cw.max(mw), ch.max(mh));
    if w * h > MAX_PIXELS {
        return Err(Failure::Broken);
    }
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let (cy, my) = (y * ch / h * cw, y * mh / h * mw);
        for x in 0..w {
            let i = cy + x * cw / w;
            match &color.px {
                Px::Gray(v) => px.extend([v[i]; 3]),
                Px::Rgb(v) => px.extend_from_slice(&v[3 * i..3 * i + 3]),
                Px::Gray16(v) => px.extend([(v[i] >> 8) as u8; 3]),
            }
            px.push((f64::from(a[my + x * mw / w]) * opacity).round() as u8);
        }
    }
    done(bc_image::png_raw(&px, w as u32, h as u32, 4))
}
