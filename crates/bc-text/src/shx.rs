//! Skompilowane fonty SHX (REQ-05-004): odmiany `shapes` i `unifont`.
//!
//! Kody opisu kształtu są opisane w publicznej dokumentacji plików SHP. Plik jest daną
//! z zewnątrz: każdy odczyt sprawdza granice, a podkształty mają limit zagnieżdżenia
//! i liczby kroków.

use std::collections::HashMap;

use bc_geom::{BezPath, Point, Vec2};

use crate::stroke::{Glyph, StrokeFont};
use crate::TextError;

const MAX_DEPTH: u32 = 8;
/// Najwyżej tyle kroków rysowania jednego znaku.
const MAX_STEPS: usize = 20_000;

fn bad(m: &str) -> TextError {
    TextError::BadFont(format!("SHX: {m}"))
}

struct Reader<'a> {
    d: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], TextError> {
        let e = self.i.checked_add(n).filter(|e| *e <= self.d.len());
        let e = e.ok_or_else(|| bad("plik jest ucięty"))?;
        let s = &self.d[self.i..e];
        self.i = e;
        Ok(s)
    }

    fn u16(&mut self) -> Result<u16, TextError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
}

/// Dzieli dane na nazwę (do bajtu 0) i resztę.
fn named(d: &[u8]) -> (&[u8], &[u8]) {
    match d.iter().position(|b| *b == 0) {
        Some(i) => (&d[..i], &d[i + 1..]),
        None => (&[], d),
    }
}

pub fn parse(data: &[u8]) -> Result<StrokeFont, TextError> {
    let end = data
        .iter()
        .take(64)
        .position(|b| *b == 0x1a)
        .ok_or_else(|| bad("brak nagłówka"))?;
    let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
    if head.contains("bigfont") {
        return Err(bad(
            "odmiana bigfont (pisma wschodnioazjatyckie) nie jest obsługiwana",
        ));
    }
    let unicode = head.contains("unifont");
    if !unicode && !head.contains("shapes") {
        return Err(bad("nieznany nagłówek"));
    }
    let mut r = Reader {
        d: data,
        i: end + 1,
    };
    let mut shapes: HashMap<u16, &[u8]> = HashMap::new();
    let info: &[u8];
    if unicode {
        let count = r.u16()?;
        let len = r.u16()?;
        info = r.take(len.into())?;
        for _ in 1..count.max(1) {
            let code = r.u16()?;
            let len = r.u16()?;
            shapes.insert(code, r.take(len.into())?);
        }
    } else {
        r.u16()?;
        r.u16()?;
        let count = r.u16()?;
        let mut table = Vec::new();
        for _ in 0..count {
            table.push((r.u16()?, r.u16()?));
        }
        for (code, len) in table {
            shapes.insert(code, r.take(len.into())?);
        }
        info = shapes
            .remove(&0)
            .ok_or_else(|| bad("to plik kształtów, a nie font"))?;
    }
    let (name, metrics) = named(info);
    let [above, below, ..] = *metrics else {
        return Err(bad("brak wysokości liter"));
    };
    if above == 0 {
        return Err(bad("wysokość liter równa 0"));
    }
    let mut out = StrokeFont {
        family: String::from_utf8_lossy(name).trim().to_string(),
        cap: above.into(),
        // odstęp wierszy: kształt 10 (nowy wiersz) opisuje go rzadko poprawnie
        line: (f64::from(above) + f64::from(below)) * 1.25,
        ..StrokeFont::default()
    };
    for code in shapes.keys() {
        let ch = if unicode {
            char::from_u32((*code).into())
        } else {
            u8::try_from(*code).ok().map(cp1250)
        };
        let Some(ch) = ch.filter(|c| !c.is_control()) else {
            continue;
        };
        let mut pen = Pen::new(&shapes, unicode);
        pen.run(*code, 0);
        out.glyphs.insert(ch, pen.finish());
    }
    if out.glyphs.is_empty() {
        return Err(bad("brak znaków"));
    }
    Ok(out)
}

/// Znak strony kodowej 1250 (stare fonty SHX z polskimi literami).
fn cp1250(b: u8) -> char {
    match b {
        0xA5 => 'Ą',
        0xC6 => 'Ć',
        0xCA => 'Ę',
        0xA3 => 'Ł',
        0xD1 => 'Ń',
        0xD3 => 'Ó',
        0x8C => 'Ś',
        0x8F => 'Ź',
        0xAF => 'Ż',
        0xB9 => 'ą',
        0xE6 => 'ć',
        0xEA => 'ę',
        0xB3 => 'ł',
        0xF1 => 'ń',
        0xF3 => 'ó',
        0x9C => 'ś',
        0x9F => 'ź',
        0xBF => 'ż',
        _ => char::from(b),
    }
}

struct Pen<'a> {
    shapes: &'a HashMap<u16, &'a [u8]>,
    unicode: bool,
    at: Point,
    down: bool,
    scale: f64,
    stack: Vec<Point>,
    path: BezPath,
    /// Czy bieżąca kreska ma już punkt startowy w `path`.
    open: bool,
    steps: usize,
}

impl<'a> Pen<'a> {
    fn new(shapes: &'a HashMap<u16, &'a [u8]>, unicode: bool) -> Self {
        Pen {
            shapes,
            unicode,
            at: Point::ORIGIN,
            down: true,
            scale: 1.0,
            stack: Vec::new(),
            path: BezPath::new(),
            open: false,
            steps: 0,
        }
    }

    fn finish(self) -> Glyph {
        Glyph {
            advance: self.at.x,
            strokes: bc_geom::subpaths(&self.path),
        }
    }

    fn start(&mut self) {
        if !self.open {
            self.path.move_to(self.at);
            self.open = true;
        }
    }

    fn go(&mut self, v: Vec2) {
        let to = self.at + v * self.scale;
        if self.down {
            self.start();
            self.path.line_to(to);
        }
        self.at = to;
    }

    /// Łuk o środku względem pióra; kąty w radianach.
    fn arc(&mut self, r: f64, from: f64, sweep: f64) {
        let r = r * self.scale;
        let c = self.at - Vec2::from_angle(from) * r;
        let a = kurbo_arc(c, r, from, sweep);
        if self.down {
            self.start();
            self.path.extend(a);
        }
        self.at = c + Vec2::from_angle(from + sweep) * r;
    }

    /// Odcinek z wygięciem: 127 = półokrąg w lewo od kierunku ruchu… ujemne w drugą stronę.
    fn bulge(&mut self, v: Vec2, bulge: i8) {
        let b = f64::from(bulge) / 127.0;
        let chord = v.hypot();
        if bulge == 0 || chord == 0.0 {
            return self.go(v);
        }
        // strzałka b × połowa cięciwy; dodatnie wygięcie to łuk przeciwnie do zegara
        let sweep = 4.0 * b.atan();
        let r = chord / 2.0 / (sweep / 2.0).sin().abs();
        let dir = v.atan2();
        let from = dir - sweep / 2.0 - std::f64::consts::FRAC_PI_2 * sweep.signum();
        self.arc(r, from, sweep);
    }

    fn run(&mut self, code: u16, depth: u32) {
        let Some(d) = self.shapes.get(&code) else {
            return;
        };
        let d = named(d).1;
        let mut i = 0;
        // kod 14: następne polecenie dotyczy tylko pisma pionowego
        let mut skip = false;
        while let Some(&b) = d.get(i) {
            i += 1;
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return;
            }
            let draw = !std::mem::take(&mut skip);
            let arg = |k: usize| d.get(i + k).copied();
            let s = |k: usize| arg(k).map(|v| f64::from(v as i8));
            match b {
                0 => return,
                1 if draw => self.down = true,
                2 if draw => {
                    self.down = false;
                    self.open = false;
                }
                1 | 2 => {}
                3 | 4 => {
                    let Some(k) = arg(0) else { return };
                    i += 1;
                    if draw && k != 0 {
                        let k = f64::from(k);
                        self.scale *= if b == 3 { 1.0 / k } else { k };
                        self.scale = self.scale.clamp(1e-6, 1e6);
                    }
                }
                5 if draw => {
                    if self.stack.len() < 64 {
                        self.stack.push(self.at);
                    }
                }
                6 if draw => {
                    if let Some(p) = self.stack.pop() {
                        self.at = p;
                        self.open = false;
                    }
                }
                5 | 6 => {}
                7 => {
                    let sub = if self.unicode {
                        let (Some(a), Some(b)) = (arg(0), arg(1)) else {
                            return;
                        };
                        i += 2;
                        u16::from_be_bytes([a, b])
                    } else {
                        let Some(a) = arg(0) else { return };
                        i += 1;
                        a.into()
                    };
                    if draw && depth < MAX_DEPTH {
                        self.run(sub, depth + 1);
                    }
                }
                8 => {
                    let (Some(x), Some(y)) = (s(0), s(1)) else {
                        return;
                    };
                    i += 2;
                    if draw {
                        self.go(Vec2::new(x, y));
                    }
                }
                9 => loop {
                    let (Some(&x), Some(&y)) = (d.get(i), d.get(i + 1)) else {
                        return;
                    };
                    i += 2;
                    if (x, y) == (0, 0) {
                        break;
                    }
                    if draw {
                        self.go(Vec2::new(f64::from(x as i8), f64::from(y as i8)));
                    }
                },
                10 => {
                    let (Some(r), Some(sc)) = (arg(0), arg(1)) else {
                        return;
                    };
                    i += 2;
                    if draw {
                        let (from, sweep) = octant(sc);
                        self.arc(r.into(), from, sweep);
                    }
                }
                11 => {
                    let (Some(a), Some(b), Some(hi), Some(lo), Some(sc)) =
                        (arg(0), arg(1), arg(2), arg(3), arg(4))
                    else {
                        return;
                    };
                    i += 5;
                    if draw {
                        // przesunięcia początku i końca w 1/256 oktantu
                        let oct = std::f64::consts::FRAC_PI_4;
                        let (from, sweep) = octant(sc);
                        let sign = sweep.signum();
                        let start = f64::from(a) / 256.0 * oct;
                        let mut len = sweep.abs() - start;
                        if b != 0 {
                            len -= oct * (1.0 - f64::from(b) / 256.0);
                        }
                        let r = f64::from(u16::from_be_bytes([hi, lo]));
                        self.arc(r, from + sign * start, sign * len.max(0.0));
                    }
                }
                12 => {
                    let (Some(x), Some(y), Some(k)) = (s(0), s(1), arg(2)) else {
                        return;
                    };
                    i += 3;
                    if draw {
                        self.bulge(Vec2::new(x, y), k as i8);
                    }
                }
                13 => loop {
                    let (Some(&x), Some(&y)) = (d.get(i), d.get(i + 1)) else {
                        return;
                    };
                    i += 2;
                    if (x, y) == (0, 0) {
                        break;
                    }
                    let Some(&k) = d.get(i) else { return };
                    i += 1;
                    if draw {
                        let v = Vec2::new(f64::from(x as i8), f64::from(y as i8));
                        self.bulge(v, k as i8);
                    }
                },
                14 => skip = true,
                15 => {}
                // wektor: długość i jeden z 16 kierunków
                _ if draw => self.go(direction(b & 15) * f64::from(b >> 4)),
                _ => {}
            }
        }
    }
}

/// Początek i rozwartość łuku z oktantów: `sc` = kierunek, oktant startu, liczba oktantów.
fn octant(sc: u8) -> (f64, f64) {
    let oct = std::f64::consts::FRAC_PI_4;
    let start = f64::from((sc >> 4) & 7) * oct;
    let n = match sc & 7 {
        0 => 8.0,
        n => f64::from(n),
    };
    let sign = if sc & 0x80 != 0 { -1.0 } else { 1.0 };
    (start, sign * n * oct)
}

/// Kierunki leżą na kwadracie, a nie na okręgu: 1 to (1; 0,5), 2 to (1; 1).
fn direction(d: u8) -> Vec2 {
    let t = |k: u8| match k & 15 {
        0..=2 => f64::from(k & 15) / 2.0,
        3..=5 => 1.0,
        6..=10 => (8.0 - f64::from(k & 15)) / 2.0,
        11..=13 => -1.0,
        k => (f64::from(k) - 16.0) / 2.0,
    };
    Vec2::new(t(d.wrapping_add(4)), t(d))
}

fn kurbo_arc(c: Point, r: f64, from: f64, sweep: f64) -> Vec<bc_geom::PathEl> {
    use bc_geom::PathEl;
    // ćwiartki krzywą Béziera: błąd poniżej 0,03 % promienia
    let n = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
    let step = sweep / n;
    let k = 4.0 / 3.0 * (step / 4.0).tan() * r;
    (0..n as usize)
        .map(|i| {
            let a = from + step * i as f64;
            let b = a + step;
            let (ua, ub) = (Vec2::from_angle(a), Vec2::from_angle(b));
            let (p, q) = (c + ua * r, c + ub * r);
            PathEl::CurveTo(
                p + Vec2::new(-ua.y, ua.x) * k,
                q - Vec2::new(-ub.y, ub.x) * k,
                q,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn req_05_004_sixteen_directions() {
        let d: Vec<(f64, f64)> = (0..16).map(|i| (direction(i).x, direction(i).y)).collect();
        assert_eq!(d[0], (1.0, 0.0));
        assert_eq!(d[1], (1.0, 0.5));
        assert_eq!(d[2], (1.0, 1.0));
        assert_eq!(d[3], (0.5, 1.0));
        assert_eq!(d[4], (0.0, 1.0));
        assert_eq!(d[6], (-1.0, 1.0));
        assert_eq!(d[8], (-1.0, 0.0));
        assert_eq!(d[10], (-1.0, -1.0));
        assert_eq!(d[12], (0.0, -1.0));
        assert_eq!(d[14], (1.0, -1.0));
        assert_eq!(d[15], (1.0, -0.5));
    }

    #[test]
    fn req_05_004_bulge_arc_ends_and_side() {
        let shapes = HashMap::new();
        let mut p = Pen::new(&shapes, false);
        // półokrąg z (0, 0) do (4, 0): przeciwnie do zegara, czyli dołem
        p.bulge(Vec2::new(4.0, 0.0), 127);
        assert!((p.at - Point::new(4.0, 0.0)).hypot() < 1e-9);
        let b = bc_geom::bbox(&p.path).unwrap();
        assert!((b.y0 + 2.0).abs() < 1e-2 && b.y1.abs() < 1e-9, "{b:?}");
        let mut p = Pen::new(&shapes, false);
        p.bulge(Vec2::new(4.0, 0.0), -127);
        let b = bc_geom::bbox(&p.path).unwrap();
        assert!((b.y1 - 2.0).abs() < 1e-2, "{b:?}");
    }
}
