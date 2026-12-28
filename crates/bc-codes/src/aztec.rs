//! Aztec (ISO/IEC 24778): symbole małe (1–4 warstwy) i pełne (4–32 warstwy).

use crate::{data, needs_eci, param, rs::Field, CodeError, Matrix};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Upper,
    Lower,
    Mixed,
    Punct,
    Digit,
}

const MIXED_TAIL: &[u8; 12] = b"\x1b\x1c\x1d\x1e\x1f@\\^_`|~";
const PUNCT_TAIL: &[u8; 25] = b"!\"#$%&'()*+,-./:;<=>?[]{}";

use Mode::{Digit, Lower, Mixed, Punct, Upper};

impl Mode {
    fn bits(self) -> usize {
        if self == Digit {
            4
        } else {
            5
        }
    }

    fn find(self, c: u8) -> Option<usize> {
        let tail = |t: &[u8], first: usize| t.iter().position(|x| *x == c).map(|i| first + i);
        match (self, c) {
            (Upper | Lower | Mixed | Digit, b' ') => Some(1),
            (Upper, b'A'..=b'Z') => Some(usize::from(c - b'A') + 2),
            (Lower, b'a'..=b'z') => Some(usize::from(c - b'a') + 2),
            (Mixed, 1..=13) => Some(usize::from(c) + 1),
            (Mixed, 127) => Some(27),
            (Mixed, _) => tail(MIXED_TAIL, 15),
            (Punct, b'\r') => Some(1),
            (Punct, _) => tail(PUNCT_TAIL, 6),
            (Digit, b'0'..=b'9') => Some(usize::from(c - b'0') + 2),
            (Digit, b',') => Some(12),
            (Digit, b'.') => Some(13),
            _ => None,
        }
    }

    /// Kolejne przełączenia: (słowo w bieżącym trybie, nowy tryb).
    fn path(self, to: Mode) -> &'static [(usize, Mode)] {
        match (self, to) {
            (Upper, Lower) => &[(28, Lower)],
            (Upper, Mixed) => &[(29, Mixed)],
            (Upper, Digit) => &[(30, Digit)],
            (Upper, Punct) => &[(29, Mixed), (30, Punct)],
            (Lower, Upper) => &[(30, Digit), (14, Upper)],
            (Lower, Mixed) => &[(29, Mixed)],
            (Lower, Digit) => &[(30, Digit)],
            (Lower, Punct) => &[(29, Mixed), (30, Punct)],
            (Mixed, Upper) => &[(29, Upper)],
            (Mixed, Lower) => &[(28, Lower)],
            (Mixed, Digit) => &[(29, Upper), (30, Digit)],
            (Mixed, Punct) => &[(30, Punct)],
            (Punct, Upper) => &[(31, Upper)],
            (Punct, Lower) => &[(31, Upper), (28, Lower)],
            (Punct, Mixed) => &[(31, Upper), (29, Mixed)],
            (Punct, Digit) => &[(31, Upper), (30, Digit)],
            (Digit, Upper) => &[(14, Upper)],
            (Digit, Lower) => &[(14, Upper), (28, Lower)],
            (Digit, Mixed) => &[(14, Upper), (29, Mixed)],
            (Digit, Punct) => &[(14, Upper), (29, Mixed), (30, Punct)],
            _ => &[],
        }
    }
}

const MODES: [Mode; 5] = [Upper, Lower, Digit, Mixed, Punct];

struct Writer {
    bits: Vec<bool>,
    mode: Mode,
}

impl Writer {
    fn push(&mut self, v: usize, n: usize) {
        self.bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    }

    fn go(&mut self, to: Mode) {
        for (word, next) in self.mode.path(to) {
            self.push(*word, self.mode.bits());
            self.mode = *next;
        }
    }

    /// Bajty spoza tabel znaków.
    fn binary(&mut self, d: &[u8]) {
        if matches!(self.mode, Punct | Digit) {
            self.go(Upper);
        }
        for part in d.chunks(2047 + 31) {
            self.push(31, 5);
            if part.len() <= 31 {
                self.push(part.len(), 5);
            } else {
                self.push(0, 5);
                self.push(part.len() - 31, 11);
            }
            for b in part {
                self.push(usize::from(*b), 8);
            }
        }
    }
}

fn high_level(d: &str) -> Vec<bool> {
    let mut w = Writer {
        bits: Vec::new(),
        mode: Upper,
    };
    if needs_eci(d) {
        // PS, FLG(2), „26” w tabeli cyfr
        w.push(0, 5);
        w.push(0, 5);
        w.push(2, 3);
        w.push(4, 4);
        w.push(8, 4);
    }
    let d = d.as_bytes();
    let known = |c: u8| MODES.iter().any(|m| m.find(c).is_some());
    let mut i = 0;
    while i < d.len() {
        let c = d[i];
        if !known(c) {
            let n = d[i..].iter().take_while(|c| !known(**c)).count();
            w.binary(&d[i..i + n]);
            i += n;
            continue;
        }
        if let Some(v) = w.mode.find(c) {
            w.push(v, w.mode.bits());
        } else if let (Some(v), true) = (
            Punct.find(c),
            d.get(i + 1).is_none_or(|n| Punct.find(*n).is_none()),
        ) {
            // pojedynczy znak przestankowy: samo przesunięcie
            w.push(0, w.mode.bits());
            w.push(v, 5);
        } else {
            let to = MODES
                .into_iter()
                .find(|m| m.find(c).is_some())
                .expect("znany znak");
            w.go(to);
            let v = w.mode.find(c).expect("znak trybu");
            w.push(v, w.mode.bits());
        }
        i += 1;
    }
    w.bits
}

fn word_size(layers: usize) -> usize {
    match layers {
        0..=2 => 6,
        3..=8 => 8,
        9..=22 => 10,
        _ => 12,
    }
}

/// Dzieli bity na słowa; słowo z samych zer albo jedynek dostaje bit rozróżniający.
fn stuff(bits: &[bool], n: usize) -> Vec<u16> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bits.len() {
        // brakujące bity na końcu to jedynki
        let v = (0..n).fold(0usize, |a, k| {
            a << 1 | usize::from(bits.get(i + k).copied().unwrap_or(true))
        });
        let mask = (1 << n) - 2;
        let (w, used) = if v & mask == mask {
            (v & mask, n - 1)
        } else if v & mask == 0 {
            (v | 1, n - 1)
        } else {
            (v, n)
        };
        out.push(w as u16);
        i += used;
    }
    out
}

fn field(n: usize) -> Field {
    match n {
        4 => Field::new(16, 0x13),
        6 => Field::new(64, 0x43),
        8 => Field::new(256, 0x12D),
        10 => Field::new(1024, 0x409),
        _ => Field::new(4096, 0x1069),
    }
}

/// Bity warstw: dane wyrównane do końca, potem korekcja.
fn with_check(words: &[u16], total_bits: usize, n: usize) -> Vec<bool> {
    let total = total_bits / n;
    let check = field(n).remainder(words, total - words.len(), 1);
    let mut out = vec![false; total_bits % n];
    for w in words.iter().chain(&check) {
        out.extend((0..n).rev().map(|i| w >> i & 1 == 1));
    }
    out
}

pub fn encode(d: &str, percent: &str) -> Result<Matrix, CodeError> {
    let percent: usize = match percent.parse() {
        Ok(p) if (5..=90).contains(&p) => p,
        _ => return param("korekcja błędów Aztec: procent od 5 do 90"),
    };
    let bits = high_level(d);
    // małe symbole przed pełnymi; pełne od 4 warstw, bo mniejsze zastępuje mały
    let sizes = (1..=4)
        .map(|l| (true, l))
        .chain((4..=32).map(|l| (false, l)));
    for (compact, layers) in sizes {
        let total = (if compact { 88 } else { 112 } + 16 * layers) * layers;
        let n = word_size(layers);
        let words = stuff(&bits, n);
        let ec = (bits.len() * percent).div_ceil(100) + 11;
        let limit = if compact { 64 } else { 2048 };
        if words.len() <= limit && words.len() * n + ec <= total - total % n {
            let message = with_check(&words, total, n);
            return Ok(draw(compact, layers, words.len(), &message));
        }
    }
    data("Aztec: treść się nie mieści — skróć ją albo zmniejsz korekcję")
}

fn draw(compact: bool, layers: usize, words: usize, message: &[bool]) -> Matrix {
    let base = if compact { 11 } else { 14 } + 4 * layers;
    // pełny symbol: co 16 modułów linia odniesienia, którą dane omijają
    let (side, map): (usize, Vec<usize>) = if compact {
        (base, (0..base).collect())
    } else {
        let side = base + 1 + 2 * ((base / 2 - 1) / 15);
        let (half, center) = (base / 2, side / 2);
        let mut map = vec![0; base];
        for i in 0..half {
            let k = i + i / 15;
            map[half - 1 - i] = center - k - 1;
            map[half + i] = center + k + 1;
        }
        (side, map)
    };
    let mut m = Matrix::new(side, side);
    let c = side / 2;
    if !compact {
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x.abs_diff(c), y.abs_diff(c));
                let on = dx % 16 == 0 && dy % 2 == 0 || dy % 16 == 0 && dx % 2 == 0;
                m.set(x, y, on);
            }
        }
    }
    let mut at = 0;
    for i in 0..layers {
        let row = (layers - i) * 4 + if compact { 9 } else { 12 };
        let (near, far) = (2 * i, base - 1 - 2 * i);
        for j in 0..row {
            for k in 0..2 {
                let bit = |side: usize| message[at + 2 * side * row + 2 * j + k];
                m.set(map[near + k], map[near + j], bit(0));
                m.set(map[near + j], map[far - k], bit(1));
                m.set(map[far - k], map[far - j], bit(2));
                m.set(map[far - j], map[near + k], bit(3));
            }
        }
        at += 8 * row;
    }
    // celownik i jego znaczniki kierunku
    let r = if compact { 5 } else { 7 };
    for y in c - r..=c + r {
        for x in c - r..=c + r {
            let d = x.abs_diff(c).max(y.abs_diff(c));
            m.set(x, y, d < r && d % 2 == 0);
        }
    }
    for (x, y) in [
        (c - r, c - r),
        (c - r + 1, c - r),
        (c - r, c - r + 1),
        (c + r, c - r),
        (c + r, c - r + 1),
        (c + r, c + r - 1),
    ] {
        m.set(x, y, true);
    }
    // liczba warstw i słów wokół celownika
    let head = if compact {
        (layers - 1) << 6 | (words - 1)
    } else {
        (layers - 1) << 11 | (words - 1)
    };
    let (quads, total) = if compact { (2, 28) } else { (4, 40) };
    let nibbles: Vec<u16> = (0..quads)
        .rev()
        .map(|i| (head >> (4 * i) & 15) as u16)
        .collect();
    let mode = with_check(&nibbles, total, 4);
    let n = total / 4;
    for i in 0..n {
        let o = c - n / 2 + i + usize::from(!compact && i >= 5);
        m.set(o, c - r, mode[i]);
        m.set(c + r, o, mode[n + i]);
        m.set(o, c + r, mode[3 * n - 1 - i]);
        m.set(c - r, o, mode[4 * n - 1 - i]);
    }
    m
}
