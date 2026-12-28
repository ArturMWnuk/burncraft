//! Data Matrix ECC 200 (ISO/IEC 16022), symbole kwadratowe.

use crate::{data, gs1, needs_eci, rs::Field, CodeError, Matrix};

/// (bok, słowa danych, słowa korekcji, bloki, pola na bok)
const SIZES: [(usize, usize, usize, usize, usize); 24] = [
    (10, 3, 5, 1, 1),
    (12, 5, 7, 1, 1),
    (14, 8, 10, 1, 1),
    (16, 12, 12, 1, 1),
    (18, 18, 14, 1, 1),
    (20, 22, 18, 1, 1),
    (22, 30, 20, 1, 1),
    (24, 36, 24, 1, 1),
    (26, 44, 28, 1, 1),
    (32, 62, 36, 1, 2),
    (36, 86, 42, 1, 2),
    (40, 114, 48, 1, 2),
    (44, 144, 56, 1, 2),
    (48, 174, 68, 1, 2),
    (52, 204, 84, 2, 2),
    (64, 280, 112, 2, 4),
    (72, 368, 144, 4, 4),
    (80, 456, 192, 4, 4),
    (88, 576, 224, 4, 4),
    (96, 696, 272, 4, 4),
    (104, 816, 336, 6, 4),
    (120, 1050, 408, 6, 6),
    (132, 1304, 496, 8, 6),
    (144, 1558, 620, 10, 6),
];

const PAD: u16 = 129;
const BASE256: u16 = 231;
const FNC1: u16 = 232;
const ECI: u16 = 241;

/// Kodowanie ASCII: pary cyfr w jednym słowie.
fn ascii(out: &mut Vec<u16>, d: &[Option<u8>]) {
    let mut i = 0;
    while i < d.len() {
        match (d[i], d.get(i + 1).copied().flatten()) {
            (None, _) => out.push(FNC1),
            (Some(a), Some(b)) if a.is_ascii_digit() && b.is_ascii_digit() => {
                out.push(130 + u16::from(a - b'0') * 10 + u16::from(b - b'0'));
                i += 1;
            }
            (Some(a), _) => out.push(u16::from(a) + 1),
        }
        i += 1;
    }
}

pub fn encode(d: &str) -> Result<Matrix, CodeError> {
    let mut words = Vec::new();
    if needs_eci(d) {
        // ECI 26 = UTF-8, potem bajty z losowaniem zależnym od położenia
        words.extend([ECI, 27, BASE256]);
        let n = d.len();
        let mut body = Vec::new();
        if n < 250 {
            body.push(n);
        } else {
            body.extend([n / 250 + 249, n % 250]);
        }
        body.extend(d.bytes().map(usize::from));
        for v in body {
            let r = 149 * (words.len() + 1) % 255 + 1;
            words.push(((v + r) % 256) as u16);
        }
    } else {
        ascii(&mut words, &d.bytes().map(Some).collect::<Vec<_>>());
    }
    symbol(words)
}

pub fn encode_gs1(g: &gs1::Elements) -> Result<Matrix, CodeError> {
    let mut words = Vec::new();
    ascii(&mut words, &g.chars());
    symbol(words)
}

fn symbol(mut words: Vec<u16>) -> Result<Matrix, CodeError> {
    let Some(&(side, cap, ec, blocks, regions)) = SIZES.iter().find(|s| s.1 >= words.len()) else {
        return data("Data Matrix: treść się nie mieści — skróć ją");
    };
    if words.len() < cap {
        words.push(PAD);
    }
    while words.len() < cap {
        let v = usize::from(PAD) + 149 * (words.len() + 1) % 253 + 1;
        words.push(if v > 254 { v - 254 } else { v } as u16);
    }
    let field = Field::new(256, 0x12D);
    let n = ec / blocks;
    let checks: Vec<Vec<u16>> = (0..blocks)
        .map(|b| {
            let part: Vec<u16> = words.iter().skip(b).step_by(blocks).copied().collect();
            field.remainder(&part, n, 1)
        })
        .collect();
    // przeplot korekcji biegnie dalej od miejsca, w którym skończyły się dane
    for i in 0..ec {
        words.push(checks[(cap + i) % blocks][i / blocks]);
    }
    let inner = side - 2 * regions;
    let bits = place(inner, &words);
    let mut m = Matrix::new(side, side);
    let step = side / regions;
    for y in 0..side {
        for x in 0..side {
            let (rx, ry) = (x % step, y % step);
            let dark = if rx == 0 || ry == step - 1 {
                true
            } else if ry == 0 {
                rx % 2 == 0
            } else if rx == step - 1 {
                ry % 2 == 1
            } else {
                bits.get(x - 2 * (x / step) - 1, y - 2 * (y / step) - 1)
            };
            m.set(x, y, dark);
        }
    }
    Ok(m)
}

/// Rozkład bitów słów po polu danych (załącznik F normy).
struct Placer<'a> {
    n: isize,
    m: Matrix,
    used: Matrix,
    words: &'a [u16],
}

impl Placer<'_> {
    fn bit(&mut self, row: isize, col: isize, word: usize, bit: usize) {
        let n = self.n;
        let (mut r, mut c) = (row, col);
        if r < 0 {
            r += n;
            c += 4 - (n + 4) % 8;
        }
        if c < 0 {
            c += n;
            r += 4 - (n + 4) % 8;
        }
        let dark = self.words[word] >> (7 - bit) & 1 == 1;
        self.m.set(c as usize, r as usize, dark);
        self.used.set(c as usize, r as usize, true);
    }

    fn all(&mut self, word: usize, at: [(isize, isize); 8]) {
        for (i, (r, c)) in at.into_iter().enumerate() {
            self.bit(r, c, word, i);
        }
    }

    fn free(&self, r: isize, c: isize) -> bool {
        !self.used.get(c as usize, r as usize)
    }

    fn utah(&mut self, r: isize, c: isize, word: usize) {
        self.all(
            word,
            [
                (r - 2, c - 2),
                (r - 2, c - 1),
                (r - 1, c - 2),
                (r - 1, c - 1),
                (r - 1, c),
                (r, c - 2),
                (r, c - 1),
                (r, c),
            ],
        );
    }
}

fn place(side: usize, words: &[u16]) -> Matrix {
    let n = side as isize;
    let mut p = Placer {
        n,
        m: Matrix::new(side, side),
        used: Matrix::new(side, side),
        words,
    };
    let (mut r, mut c, mut w) = (4isize, 0isize, 0usize);
    loop {
        // cztery szczególne układy narożne
        let corner = if (r, c) == (n, 0) {
            Some([
                (n - 1, 0),
                (n - 1, 1),
                (n - 1, 2),
                (0, n - 2),
                (0, n - 1),
                (1, n - 1),
                (2, n - 1),
                (3, n - 1),
            ])
        } else if (r, c) == (n - 2, 0) && n % 4 != 0 {
            Some([
                (n - 3, 0),
                (n - 2, 0),
                (n - 1, 0),
                (0, n - 4),
                (0, n - 3),
                (0, n - 2),
                (0, n - 1),
                (1, n - 1),
            ])
        } else {
            None
        };
        if let Some(at) = corner {
            p.all(w, at);
            w += 1;
        }
        loop {
            if r < n && c >= 0 && p.free(r, c) {
                p.utah(r, c, w);
                w += 1;
            }
            r -= 2;
            c += 2;
            if r < 0 || c >= n {
                break;
            }
        }
        r += 1;
        c += 3;
        loop {
            if r >= 0 && c < n && p.free(r, c) {
                p.utah(r, c, w);
                w += 1;
            }
            r += 2;
            c -= 2;
            if r >= n || c < 0 {
                break;
            }
        }
        r += 3;
        c += 1;
        if r >= n && c >= n {
            break;
        }
    }
    // niezajęty narożnik ma stały wzór
    if p.free(n - 1, n - 1) {
        p.m.set(side - 1, side - 1, true);
        p.m.set(side - 2, side - 2, true);
    }
    p.m
}
