//! Przestrzenie barw PDF sprowadzone do RGB (bez profili ICC).

use lopdf::{Dictionary, Document, Object};

/// Najwięcej składowych jednej barwy.
const MAX_COMPONENTS: usize = 32;
/// Limit danych funkcji i palety po rozpakowaniu.
const MAX_TABLE: usize = 16 << 20;

#[derive(Debug, Clone)]
pub(super) enum Space {
    Gray,
    Rgb,
    Cmyk,
    Lab,
    Indexed(Box<Space>, Vec<u8>),
    /// Kolor dodatkowy (Separation, DeviceN): liczba składowych, barwa zastępcza, przeliczenie.
    Tint(usize, Box<Space>, Func),
    Pattern,
}

#[derive(Debug, Clone)]
pub(super) enum Func {
    /// Wykładnicza (typ 2).
    Power(Vec<f64>, Vec<f64>, f64),
    /// Sklejana (typ 3): dziedzina, granice, kodowanie, części.
    Stitch([f64; 2], Vec<f64>, Vec<f64>, Vec<Func>),
    /// Próbkowana (typ 0): rozmiary, zakresy wyjścia, próbki 0–1.
    Sampled(Vec<usize>, Vec<[f64; 2]>, Vec<f64>),
    /// Osobna funkcja dla każdej składowej wyniku.
    Each(Vec<Func>),
    /// Program PostScript albo uszkodzona funkcja.
    Unknown,
}

pub(super) fn nums(doc: &Document, o: &Object) -> Vec<f64> {
    match doc.dereference(o) {
        Ok((_, Object::Array(a))) => a
            .iter()
            .take(4096)
            .filter_map(|v| doc.dereference(v).ok()?.1.as_float_f64().ok())
            .filter(|v| v.is_finite())
            .collect(),
        _ => Vec::new(),
    }
}

impl Func {
    pub fn read(doc: &Document, o: &Object, depth: u8) -> Func {
        Self::parse(doc, o, depth).unwrap_or(Func::Unknown)
    }

    fn parse(doc: &Document, o: &Object, depth: u8) -> Option<Func> {
        if depth > 8 {
            return None;
        }
        let (_, o) = doc.dereference(o).ok()?;
        if let Object::Array(a) = o {
            return Some(Func::Each(
                a.iter()
                    .take(MAX_COMPONENTS)
                    .map(|f| Func::read(doc, f, depth + 1))
                    .collect(),
            ));
        }
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            _ => return None,
        };
        let list = |k: &[u8]| d.get(k).map(|o| nums(doc, o)).unwrap_or_default();
        match d.get_deref(b"FunctionType", doc).ok()?.as_i64().ok()? {
            0 => {
                let s = o.as_stream().ok()?;
                let size: Vec<usize> = list(b"Size").iter().map(|v| *v as usize).collect();
                let range = pairs(&list(b"Range"));
                let bits = d.get_deref(b"BitsPerSample", doc).ok()?.as_i64().ok()?;
                let total = size
                    .iter()
                    .try_fold(range.len(), |n, s| n.checked_mul(*s))
                    .filter(|n| (1..=1 << 20).contains(n))?;
                let raw = s.decompressed_content_with_limit(MAX_TABLE).ok()?;
                let v: Vec<f64> = match bits {
                    8 => raw.iter().map(|b| f64::from(*b) / 255.0).collect(),
                    16 => raw
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| f64::from(u16::from_be_bytes([b[0], b[1]])) / 65535.0)
                        .collect(),
                    _ => return None,
                };
                (v.len() >= total).then_some(Func::Sampled(size, range, v))
            }
            2 => {
                let or = |v: Vec<f64>, d: f64| if v.is_empty() { vec![d] } else { v };
                let (c0, c1) = (or(list(b"C0"), 0.0), or(list(b"C1"), 1.0));
                let n = d.get_deref(b"N", doc).ok()?.as_float_f64().ok()?;
                (c0.len() == c1.len()).then_some(Func::Power(c0, c1, n))
            }
            3 => {
                let dom = list(b"Domain");
                let f = d.get_deref(b"Functions", doc).ok()?.as_array().ok()?;
                let f: Vec<Func> = f
                    .iter()
                    .take(256)
                    .map(|f| Func::read(doc, f, depth + 1))
                    .collect();
                let (b, e) = (list(b"Bounds"), list(b"Encode"));
                (dom.len() == 2
                    && !f.is_empty()
                    && b.len() + 1 == f.len()
                    && e.len() >= 2 * f.len())
                .then(|| Func::Stitch([dom[0], dom[1]], b, e, f))
            }
            _ => None,
        }
    }

    fn eval(&self, x: &[f64]) -> Option<Vec<f64>> {
        let t = *x.first()?;
        match self {
            Func::Power(a, b, n) => {
                let k = t.max(0.0).powf(*n);
                k.is_finite()
                    .then(|| a.iter().zip(b).map(|(a, b)| a + k * (b - a)).collect())
            }
            Func::Stitch(d, b, e, f) => {
                let t = t.clamp(d[0].min(d[1]), d[1].max(d[0]));
                let i = b.iter().take_while(|v| t >= **v).count();
                let lo = if i == 0 { d[0] } else { b[i - 1] };
                let hi = b.get(i).copied().unwrap_or(d[1]);
                let k = if hi > lo { (t - lo) / (hi - lo) } else { 0.0 };
                f[i].eval(&[e[2 * i] + k * (e[2 * i + 1] - e[2 * i])])
            }
            Func::Sampled(size, range, v) => {
                let (mut at, mut step) = (0, 1);
                for (i, n) in size.iter().enumerate() {
                    let k = x.get(i)?.clamp(0.0, 1.0) * (*n as f64 - 1.0).max(0.0);
                    at += (k.round() as usize).min(n - 1) * step;
                    step *= n;
                }
                range
                    .iter()
                    .enumerate()
                    .map(|(i, r)| Some(r[0] + v.get(at * range.len() + i)? * (r[1] - r[0])))
                    .collect()
            }
            Func::Each(f) => f
                .iter()
                .map(|f| f.eval(x)?.first().copied())
                .collect::<Option<_>>(),
            Func::Unknown => None,
        }
    }
}

fn pairs(v: &[f64]) -> Vec<[f64; 2]> {
    v.as_chunks::<2>()
        .0
        .iter()
        .take(MAX_COMPONENTS)
        .map(|c| [c[0], c[1]])
        .collect()
}

fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Space {
    /// Przestrzeń z nazwy albo tablicy; nazwy spoza standardu szukane są w zasobach.
    pub fn read(doc: &Document, res: Option<&Dictionary>, o: &Object) -> Option<Space> {
        Self::parse(doc, res, o, 0)
    }

    fn parse(doc: &Document, res: Option<&Dictionary>, o: &Object, depth: u8) -> Option<Space> {
        if depth > 8 {
            return None;
        }
        let (_, o) = doc.dereference(o).ok()?;
        let by_n = |n: i64| match n {
            1 => Some(Space::Gray),
            3 => Some(Space::Rgb),
            4 => Some(Space::Cmyk),
            _ => None,
        };
        match o {
            Object::Name(n) => match n.as_slice() {
                b"DeviceGray" | b"G" | b"CalGray" => Some(Space::Gray),
                b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(Space::Rgb),
                b"DeviceCMYK" | b"CMYK" => Some(Space::Cmyk),
                b"Pattern" => Some(Space::Pattern),
                n => {
                    let cs = res?.get_deref(b"ColorSpace", doc).ok()?.as_dict().ok()?;
                    Self::parse(doc, None, cs.get(n).ok()?, depth + 1)
                }
            },
            Object::Array(a) => {
                let name = doc.dereference(a.first()?).ok()?.1.as_name().ok()?;
                match name {
                    b"ICCBased" => {
                        let s = doc.dereference(a.get(1)?).ok()?.1.as_stream().ok()?;
                        by_n(s.dict.get_deref(b"N", doc).ok()?.as_i64().ok()?)
                    }
                    b"Lab" => Some(Space::Lab),
                    b"Indexed" | b"I" => {
                        let base = Self::parse(doc, res, a.get(1)?, depth + 1)?;
                        if matches!(base, Space::Indexed(..) | Space::Pattern) {
                            return None;
                        }
                        let table = match doc.dereference(a.get(3)?).ok()?.1 {
                            Object::String(s, _) => s.clone(),
                            Object::Stream(s) => {
                                s.decompressed_content_with_limit(MAX_TABLE).ok()?
                            }
                            _ => return None,
                        };
                        Some(Space::Indexed(Box::new(base), table))
                    }
                    b"Separation" | b"DeviceN" => {
                        let n = match doc.dereference(a.get(1)?).ok()?.1 {
                            Object::Array(v) => v.len(),
                            _ => 1,
                        };
                        if n == 0 || n > MAX_COMPONENTS {
                            return None;
                        }
                        let alt = Self::parse(doc, res, a.get(2)?, depth + 1)?;
                        let f = Func::read(doc, a.get(3)?, 0);
                        Some(Space::Tint(n, Box::new(alt), f))
                    }
                    b"Pattern" => Some(Space::Pattern),
                    _ => Self::parse(doc, None, a.first()?, depth + 1),
                }
            }
            _ => None,
        }
    }

    /// Liczba składowych jednej próbki.
    pub fn n(&self) -> usize {
        match self {
            Space::Gray | Space::Indexed(..) => 1,
            Space::Rgb | Space::Lab => 3,
            Space::Cmyk => 4,
            Space::Tint(n, ..) => *n,
            Space::Pattern => 0,
        }
    }

    /// Zakres próbek obrazu bez pola Decode.
    pub fn decode(&self, bits: u8) -> Vec<[f64; 2]> {
        match self {
            Space::Indexed(..) => vec![[0.0, f64::from((1u32 << bits.min(16)) - 1)]],
            Space::Lab => vec![[0.0, 100.0], [-100.0, 100.0], [-100.0, 100.0]],
            s => vec![[0.0, 1.0]; s.n()],
        }
    }

    /// Kolor początkowy po ustawieniu przestrzeni.
    pub fn initial(&self) -> [u8; 3] {
        match self {
            Space::Cmyk => [0; 3],
            Space::Tint(n, ..) => self.rgb(&vec![1.0; *n]),
            s => s.rgb(&[0.0; 4][..s.n()]),
        }
    }

    pub fn rgb(&self, c: &[f64]) -> [u8; 3] {
        let at = |i: usize| c.get(i).copied().unwrap_or(0.0);
        match self {
            Space::Gray => [byte(at(0)); 3],
            Space::Rgb => [byte(at(0)), byte(at(1)), byte(at(2))],
            Space::Cmyk => {
                let k = 1.0 - at(3).clamp(0.0, 1.0);
                [0, 1, 2].map(|i| byte((1.0 - at(i).clamp(0.0, 1.0)) * k))
            }
            Space::Lab => lab(at(0), at(1), at(2)),
            Space::Indexed(base, table) => {
                let n = base.n();
                let i = at(0).clamp(0.0, 65535.0) as usize * n;
                let range = base.decode(8);
                let v: Vec<f64> = (0..n)
                    .map(|k| {
                        let b = f64::from(table.get(i + k).copied().unwrap_or(0)) / 255.0;
                        range[k][0] + b * (range[k][1] - range[k][0])
                    })
                    .collect();
                base.rgb(&v)
            }
            Space::Tint(_, alt, f) => match f.eval(c) {
                Some(v) if v.len() == alt.n() => alt.rgb(&v),
                // nieznane przeliczenie: im więcej farby, tym ciemniej
                _ => [byte(1.0 - c.iter().copied().fold(0.0, f64::max)); 3],
            },
            Space::Pattern => [0; 3],
        }
    }
}

/// CIE L*a*b* (D50) do sRGB.
fn lab(l: f64, a: f64, b: f64) -> [u8; 3] {
    let y = (l + 16.0) / 116.0;
    let f = |t: f64| {
        if t > 6.0 / 29.0 {
            t * t * t
        } else {
            (t - 4.0 / 29.0) * 108.0 / 841.0
        }
    };
    let (x, y, z) = (0.9642 * f(y + a / 500.0), f(y), 0.8249 * f(y - b / 200.0));
    let gamma = |v: f64| {
        byte(if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        })
    };
    [
        gamma(3.1339 * x - 1.6169 * y - 0.4906 * z),
        gamma(-0.9788 * x + 1.9161 * y + 0.0335 * z),
        gamma(0.0719 * x - 0.2290 * y + 1.4052 * z),
    ]
}
