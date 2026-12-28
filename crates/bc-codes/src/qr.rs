//! QR (ISO/IEC 18004), wersje 1–40.

use crate::{data, param, rs::Field, CodeError, Matrix};

const LEVELS: [&str; 4] = ["L", "M", "Q", "H"];

/// Słowa korekcji w bloku, wg poziomu i wersji.
const EC_WORDS: [[usize; 40]; 4] = [
    [
        7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30,
        30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
    [
        10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28,
        28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
    ],
    [
        13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30,
        30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
    [
        17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30,
        30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
];

/// Liczba bloków, wg poziomu i wersji.
const BLOCKS: [[usize; 40]; 4] = [
    [
        1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13,
        14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25,
    ],
    [
        1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23,
        25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49,
    ],
    [
        1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29,
        34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68,
    ],
    [
        1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35,
        37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81,
    ],
];

const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

/// Bity symbolu poza znacznikami stałymi i formatem.
fn raw_bits(v: usize) -> usize {
    let mut n = (16 * v + 128) * v + 64;
    if v >= 2 {
        let a = v / 7 + 2;
        n -= (25 * a - 10) * a - 55;
        if v >= 7 {
            n -= 36;
        }
    }
    n
}

fn data_words(v: usize, level: usize) -> usize {
    raw_bits(v) / 8 - EC_WORDS[level][v - 1] * BLOCKS[level][v - 1]
}

fn level_of(name: &str) -> Result<usize, CodeError> {
    match LEVELS.iter().position(|l| *l == name) {
        Some(i) => Ok(i),
        None => param("korekcja błędów QR: L, M, Q albo H"),
    }
}

#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn push(&mut self, v: usize, n: usize) {
        self.0.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Numeric,
    Alnum,
    Byte,
}

impl Mode {
    fn of(d: &[u8]) -> Mode {
        if d.iter().all(u8::is_ascii_digit) {
            Mode::Numeric
        } else if d.iter().all(|c| ALNUM.contains(c)) {
            Mode::Alnum
        } else {
            Mode::Byte
        }
    }

    fn count_bits(self, v: usize) -> usize {
        let size = usize::from(v > 9) + usize::from(v > 26);
        match self {
            Mode::Numeric => [10, 12, 14][size],
            Mode::Alnum => [9, 11, 13][size],
            Mode::Byte => [8, 16, 16][size],
        }
    }

    fn body_bits(self, n: usize) -> usize {
        match self {
            Mode::Numeric => n / 3 * 10 + [0, 4, 7][n % 3],
            Mode::Alnum => n / 2 * 11 + n % 2 * 6,
            Mode::Byte => 8 * n,
        }
    }
}

/// Najwięcej cyfr, które mieści wersja (do testów wszystkich rozmiarów).
pub fn digits_capacity(v: u32, level: &str) -> Result<usize, CodeError> {
    let v = v as usize;
    let free = data_words(v, level_of(level)?) * 8 - 4 - Mode::Numeric.count_bits(v);
    Ok(free / 10 * 3 + [0, 0, 0, 0, 1, 1, 1, 2, 2, 2][free % 10])
}

pub fn encode(d: &[u8], level: &str) -> Result<Matrix, CodeError> {
    let level = level_of(level)?;
    let mode = Mode::of(d);
    // UTF-8 poza ASCII: jawne oznaczenie ECI 26
    let eci = !d.is_ascii();
    let need =
        |v: usize| 4 + mode.count_bits(v) + mode.body_bits(d.len()) + if eci { 12 } else { 0 };
    let Some(v) = (1..=40).find(|v| need(*v) <= data_words(*v, level) * 8) else {
        return data(format!(
            "QR: treść się nie mieści (poziom {}) — skróć ją albo zmniejsz korekcję",
            LEVELS[level]
        ));
    };
    let words = data_words(v, level);
    let mut b = Bits::default();
    if eci {
        b.push(0b0111, 4);
        b.push(26, 8);
    }
    let index = |c: u8| ALNUM.iter().position(|a| *a == c).expect("znak z zestawu");
    match mode {
        Mode::Numeric => {
            b.push(0b0001, 4);
            b.push(d.len(), mode.count_bits(v));
            for p in d.chunks(3) {
                let n = p.iter().fold(0, |a, c| a * 10 + usize::from(c - b'0'));
                b.push(n, [0, 4, 7, 10][p.len()]);
            }
        }
        Mode::Alnum => {
            b.push(0b0010, 4);
            b.push(d.len(), mode.count_bits(v));
            for p in d.chunks(2) {
                match p {
                    [x, y] => b.push(index(*x) * 45 + index(*y), 11),
                    _ => b.push(index(p[0]), 6),
                }
            }
        }
        Mode::Byte => {
            b.push(0b0100, 4);
            b.push(d.len(), mode.count_bits(v));
            for c in d {
                b.push(usize::from(*c), 8);
            }
        }
    }
    b.push(0, 4.min(words * 8 - b.0.len()));
    b.push(0, (8 - b.0.len() % 8) % 8);
    let mut bytes: Vec<u16> =
        b.0.chunks(8)
            .map(|c| c.iter().fold(0, |a, x| a << 1 | u16::from(*x)))
            .collect();
    for pad in [0xEC, 0x11].into_iter().cycle().take(words - bytes.len()) {
        bytes.push(pad);
    }
    Ok(draw(v, level, &interleave(v, level, &bytes)))
}

fn interleave(v: usize, level: usize, d: &[u16]) -> Vec<u16> {
    let field = Field::new(256, 0x11D);
    let (blocks, ec) = (BLOCKS[level][v - 1], EC_WORDS[level][v - 1]);
    let short = d.len() / blocks;
    let long = d.len() % blocks;
    let mut at = 0;
    let parts: Vec<(&[u16], Vec<u16>)> = (0..blocks)
        .map(|i| {
            let n = short + usize::from(i >= blocks - long);
            let p = &d[at..at + n];
            at += n;
            (p, field.remainder(p, ec, 0))
        })
        .collect();
    let mut out = Vec::with_capacity(raw_bits(v) / 8);
    for i in 0..=short {
        out.extend(parts.iter().filter_map(|p| p.0.get(i)));
    }
    for i in 0..ec {
        out.extend(parts.iter().map(|p| p.1[i]));
    }
    out
}

struct Canvas {
    m: Matrix,
    fixed: Matrix,
}

impl Canvas {
    fn put(&mut self, x: usize, y: usize, dark: bool) {
        self.m.set(x, y, dark);
        self.fixed.set(x, y, true);
    }
}

fn alignment(v: usize) -> Vec<usize> {
    if v == 1 {
        return Vec::new();
    }
    let n = v / 7 + 2;
    let step = if v == 32 {
        26
    } else {
        (v * 4 + n * 2 + 1) / (n * 2 - 2) * 2
    };
    let last = 4 * v + 10;
    let mut p: Vec<usize> = (0..n - 1).map(|i| last - i * step).collect();
    p.push(6);
    p.reverse();
    p
}

fn bch(v: usize, poly: usize, bits: usize) -> usize {
    let mut r = v;
    for _ in 0..bits {
        r = (r << 1) ^ ((r >> (bits - 1)) * poly);
    }
    v << bits | r
}

fn draw(v: usize, level: usize, words: &[u16]) -> Matrix {
    let n = 17 + 4 * v;
    let mut c = Canvas {
        m: Matrix::new(n, n),
        fixed: Matrix::new(n, n),
    };
    for i in 0..n {
        c.put(6, i, i % 2 == 0);
        c.put(i, 6, i % 2 == 0);
    }
    for (cx, cy) in [(3isize, 3isize), (n as isize - 4, 3), (3, n as isize - 4)] {
        for dy in -4..=4isize {
            for dx in -4..=4isize {
                let (x, y) = (cx + dx, cy + dy);
                if (0..n as isize).contains(&x) && (0..n as isize).contains(&y) {
                    let r = dx.abs().max(dy.abs());
                    c.put(x as usize, y as usize, r != 2 && r != 4);
                }
            }
        }
    }
    let align = alignment(v);
    for (i, ax) in align.iter().enumerate() {
        for (j, ay) in align.iter().enumerate() {
            let last = align.len() - 1;
            if matches!((i, j), (0, 0)) || (i, j) == (0, last) || (i, j) == (last, 0) {
                continue;
            }
            for dy in 0..5usize {
                for dx in 0..5usize {
                    let r = dx.abs_diff(2usize).max(dy.abs_diff(2usize));
                    c.put(ax + dx - 2, ay + dy - 2, r != 1);
                }
            }
        }
    }
    if v >= 7 {
        let bits = bch(v, 0x1F25, 12);
        for i in 0..18 {
            let dark = bits >> i & 1 == 1;
            c.put(n - 11 + i % 3, i / 3, dark);
            c.put(i / 3, n - 11 + i % 3, dark);
        }
    }
    // miejsce na format, zanim ułożą się dane
    format(&mut c, level, 0);
    let mut bits = words
        .iter()
        .flat_map(|w| (0..8).rev().map(move |i| w >> i & 1 == 1));
    let mut right = n - 1;
    let mut up = true;
    loop {
        for k in 0..n {
            let y = if up { n - 1 - k } else { k };
            for x in [right, right - 1] {
                if !c.fixed.get(x, y) {
                    c.m.set(x, y, bits.next().unwrap_or(false));
                }
            }
        }
        up = !up;
        match right {
            1 => break,
            // kolumna 6 to linia taktująca
            8 => right = 5,
            _ => right -= 2,
        }
    }
    let best = (0..8)
        .map(|k| {
            let mut t = Canvas {
                m: c.m.clone(),
                fixed: c.fixed.clone(),
            };
            mask(&mut t, k);
            format(&mut t, level, k);
            t.m
        })
        .min_by_key(penalty);
    best.expect("osiem masek")
}

fn mask(c: &mut Canvas, k: usize) {
    let n = c.m.width;
    for y in 0..n {
        for x in 0..n {
            let flip = match k {
                0 => (x + y) % 2 == 0,
                1 => y % 2 == 0,
                2 => x % 3 == 0,
                3 => (x + y) % 3 == 0,
                4 => (x / 3 + y / 2) % 2 == 0,
                5 => x * y % 2 + x * y % 3 == 0,
                6 => (x * y % 2 + x * y % 3) % 2 == 0,
                _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
            };
            if flip && !c.fixed.get(x, y) {
                c.m.set(x, y, !c.m.get(x, y));
            }
        }
    }
}

fn format(c: &mut Canvas, level: usize, mask: usize) {
    let n = c.m.width;
    let bits = bch([1, 0, 3, 2][level] << 3 | mask, 0x537, 10) ^ 0x5412;
    let bit = |i: usize| bits >> i & 1 == 1;
    for i in 0..15 {
        let (x, y) = match i {
            0..=5 => (8, i),
            6 => (8, 7),
            7 => (8, 8),
            8 => (7, 8),
            _ => (14 - i, 8),
        };
        c.put(x, y, bit(i));
        let (x, y) = if i < 8 {
            (n - 1 - i, 8)
        } else {
            (8, n - 15 + i)
        };
        c.put(x, y, bit(i));
    }
    c.put(8, n - 8, true);
}

fn penalty(m: &Matrix) -> usize {
    let n = m.width;
    let mut total = 0;
    for swap in [false, true] {
        let at = |i: usize, j: usize| if swap { m.get(j, i) } else { m.get(i, j) };
        for j in 0..n {
            let mut run = 0;
            for i in 0..n {
                run = if i > 0 && at(i, j) == at(i - 1, j) {
                    run + 1
                } else {
                    1
                };
                total += match run {
                    5 => 3,
                    6.. => 1,
                    _ => 0,
                };
            }
            // wzór podobny do narożnika: 1011101 z czterema jasnymi obok
            for i in 0..=n - 7 {
                let finder = [true, false, true, true, true, false, true];
                if finder.iter().enumerate().all(|(k, f)| at(i + k, j) == *f) {
                    let light = |r: std::ops::Range<isize>| {
                        r.clone()
                            .all(|k| !(0..n as isize).contains(&k) || !at(k as usize, j))
                    };
                    let i = i as isize;
                    total += 40 * usize::from(light(i - 4..i) || light(i + 7..i + 11));
                }
            }
        }
    }
    let mut dark = 0;
    for y in 0..n {
        for x in 0..n {
            dark += usize::from(m.get(x, y));
            if x + 1 < n && y + 1 < n {
                let v = m.get(x, y);
                let same = m.get(x + 1, y) == v && m.get(x, y + 1) == v && m.get(x + 1, y + 1) == v;
                total += 3 * usize::from(same);
            }
        }
    }
    total + (dark * 20).abs_diff(n * n * 10) / (n * n) * 10
}
