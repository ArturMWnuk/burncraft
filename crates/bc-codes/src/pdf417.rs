//! PDF417 (ISO/IEC 15438).

use std::sync::OnceLock;

use crate::{data, needs_eci, param, CodeError, Matrix};

/// Wysokość wiersza w modułach.
pub const ROW_HEIGHT: f64 = 3.0;

const START: u32 = 0x1FEA8;
const STOP: u32 = 0x3FA29;
const P: u32 = 929;

/// Wzory słów w trzech klastrach.
fn patterns() -> &'static [Vec<u32>] {
    static T: OnceLock<Vec<Vec<u32>>> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("../data/pdf417.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                l.split(' ')
                    .map(|w| u32::from_str_radix(w, 16).expect("wzór"))
                    .collect()
            })
            .collect()
    })
}

const MIXED: &[u8; 25] = b"0123456789&\r\t,:#-.$/+%*=^";
const PUNCT: &[u8; 29] = b";<>@[\\]_`~!\r\t,:\n-.$/\"|*()?{}'";

#[derive(Clone, Copy, PartialEq)]
enum Sub {
    Upper,
    Lower,
    Mixed,
    Punct,
}

impl Sub {
    fn find(self, c: u8) -> Option<u32> {
        let i = |t: &[u8]| t.iter().position(|x| *x == c).map(|i| i as u32);
        match self {
            Sub::Upper if c.is_ascii_uppercase() => Some(u32::from(c - b'A')),
            Sub::Lower if c.is_ascii_lowercase() => Some(u32::from(c - b'a')),
            Sub::Upper | Sub::Lower | Sub::Mixed if c == b' ' => Some(26),
            Sub::Mixed => i(MIXED),
            Sub::Punct => i(PUNCT),
            _ => None,
        }
    }

    /// Przełączenie na stałe.
    fn latch(self, to: Sub) -> &'static [u32] {
        use Sub::{Lower, Mixed, Punct, Upper};
        match (self, to) {
            (Upper, Lower) | (Mixed, Lower) => &[27],
            (Upper, Mixed) | (Lower, Mixed) => &[28],
            (Upper, Punct) | (Lower, Punct) => &[28, 25],
            (Lower, Upper) => &[28, 28],
            (Mixed, Upper) => &[28],
            (Mixed, Punct) => &[25],
            (Punct, Upper) => &[29],
            (Punct, Lower) => &[29, 27],
            (Punct, Mixed) => &[29, 28],
            _ => &[],
        }
    }
}

/// Czy znak da się zapisać w trybie tekstowym.
fn is_text(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\r' | 32..=126)
}

/// Tryb tekstowy: dwa znaki w słowie.
fn text(out: &mut Vec<u32>, d: &[u8]) {
    let mut v = Vec::new();
    let mut sub = Sub::Upper;
    for (i, &c) in d.iter().enumerate() {
        if let Some(x) = sub.find(c) {
            v.push(x);
            continue;
        }
        let next = d.get(i + 1).copied();
        // pojedynczy znak przestankowy: samo przesunięcie
        if sub != Sub::Punct && next.is_none_or(|n| Sub::Punct.find(n).is_none()) {
            if let Some(x) = Sub::Punct.find(c) {
                v.extend([29, x]);
                continue;
            }
        }
        // pojedyncza wielka litera wśród małych
        if sub == Sub::Lower && next.is_some_and(|n| Sub::Lower.find(n).is_some()) {
            if let Some(x) = Sub::Upper.find(c) {
                v.extend([27, x]);
                continue;
            }
        }
        let to = [Sub::Upper, Sub::Lower, Sub::Mixed, Sub::Punct]
            .into_iter()
            .find(|s| s.find(c).is_some())
            .expect("znak trybu tekstowego");
        v.extend(sub.latch(to));
        sub = to;
        v.push(sub.find(c).expect("znak zestawu"));
    }
    if v.len() % 2 == 1 {
        v.push(29);
    }
    out.extend(v.chunks(2).map(|p| p[0] * 30 + p[1]));
}

/// Tryb bajtowy: 6 bajtów w 5 słowach.
fn bytes(out: &mut Vec<u32>, d: &[u8]) {
    out.push(if d.len().is_multiple_of(6) { 924 } else { 901 });
    let (six, rest) = d.as_chunks::<6>();
    for p in six {
        let mut n = p.iter().fold(0u64, |a, b| a << 8 | u64::from(*b));
        let mut w = [0u32; 5];
        for x in w.iter_mut().rev() {
            *x = (n % 900) as u32;
            n /= 900;
        }
        out.extend(w);
    }
    out.extend(rest.iter().map(|b| u32::from(*b)));
}

/// Tryb cyfrowy: do 44 cyfr w 15 słowach.
fn numeric(out: &mut Vec<u32>, d: &[u8]) {
    out.push(902);
    for part in d.chunks(44) {
        // liczba z jedynką na początku, dzielona pisemnie przez 900
        let mut n: Vec<u32> = std::iter::once(1)
            .chain(part.iter().map(|c| u32::from(c - b'0')))
            .collect();
        let mut w = Vec::new();
        while n.iter().any(|x| *x > 0) {
            let mut r = 0;
            for x in &mut n {
                let v = r * 10 + *x;
                *x = v / 900;
                r = v % 900;
            }
            w.push(r);
        }
        out.extend(w.iter().rev());
    }
}

fn words(d: &str) -> Vec<u32> {
    let mut out = Vec::new();
    if needs_eci(d) {
        out.extend([927, 26]);
        bytes(&mut out, d.as_bytes());
        return out;
    }
    let d = d.as_bytes();
    let mut i = 0;
    let mut first = true;
    while i < d.len() {
        let count =
            |at: usize, f: &dyn Fn(u8) -> bool| d[at..].iter().take_while(|c| f(**c)).count();
        let n = count(i, &|c| c.is_ascii_digit());
        if n >= 13 {
            numeric(&mut out, &d[i..i + n]);
            i += n;
        } else if is_text(d[i]) {
            // tekst do końca albo do długiego ciągu cyfr
            let mut end = i;
            while end < d.len() && is_text(d[end]) {
                let digits = count(end, &|c| c.is_ascii_digit());
                if digits >= 13 {
                    break;
                }
                end += digits.max(1);
            }
            // tryb tekstowy jest domyślny tylko na początku
            if !first {
                out.push(900);
            }
            text(&mut out, &d[i..end]);
            i = end;
        } else {
            let n = count(i, &|c| !is_text(c));
            bytes(&mut out, &d[i..i + n]);
            i += n;
        }
        first = false;
    }
    out
}

/// Korekcja Reeda-Solomona modulo 929 z pierwiastkiem 3.
fn correction(d: &[u32], n: usize) -> Vec<u32> {
    // wielomian od najwyższej potęgi, bez wiodącej jedynki
    let mut g = vec![0u32; n];
    g[n - 1] = 1;
    let mut root = 1;
    for _ in 0..n {
        root = root * 3 % P;
        for j in 0..n {
            let next = g.get(j + 1).copied().unwrap_or(0);
            g[j] = (next + P - g[j] * root % P) % P;
        }
        // brak wiodącej jedynki: pierwszy krok wymaga jej jawnie
    }
    let mut r = vec![0u32; n];
    for x in d {
        let f = (x + r[0]) % P;
        r.rotate_left(1);
        r[n - 1] = 0;
        for (a, b) in r.iter_mut().zip(&g) {
            *a = (*a + P - f * b % P) % P;
        }
    }
    r.iter().map(|x| (P - x) % P).collect()
}

pub fn encode(d: &str, level: &str, columns: Option<u32>) -> Result<Matrix, CodeError> {
    let mut w = words(d);
    let level = match level {
        "auto" => match w.len() {
            0..=40 => 2,
            41..=160 => 3,
            161..=320 => 4,
            _ => 5,
        },
        v => v.parse().unwrap_or(2),
    };
    let ec = 2usize << level;
    let need = w.len() + 1 + ec;
    let fits = |c: usize| need <= c * 90 && need <= 928;
    let columns = match columns {
        Some(c) => c as usize,
        None => {
            // zbliżone do 3 : 1, najwyżej 90 wierszy
            (1..=30)
                .filter(|c| fits(*c))
                .min_by_key(|c| {
                    let rows = need.div_ceil(*c).max(3);
                    (17 * c + 69).abs_diff(3 * rows * ROW_HEIGHT as usize)
                })
                .unwrap_or(30)
        }
    };
    if need > 928 {
        return data("PDF417: treść się nie mieści — skróć ją albo zmniejsz korekcję");
    }
    if !fits(columns) {
        return param(format!(
            "PDF417: {columns} kolumn to za mało na tę treść i korekcję (najwyżej 90 wierszy)"
        ));
    }
    let rows = need.div_ceil(columns).max(3);
    let total = rows * columns - ec;
    if rows * columns > 928 {
        return param("PDF417: ta liczba kolumn nie pasuje do ilości treści — zmień ją o 1");
    }
    w.insert(0, total as u32);
    w.resize(total, 900);
    let check = correction(&w, ec);
    w.extend(check);

    let table = patterns();
    let width = 17 * (columns + 3) + 18;
    let mut m = Matrix::new(width, rows);
    let (r3, c1) = ((rows as u32 - 1) / 3, columns as u32 - 1);
    let lv = level * 3 + (rows as u32 - 1) % 3;
    for y in 0..rows {
        let cluster = y % 3;
        let base = 30 * (y as u32 / 3);
        let (left, right) = [(r3, c1), (lv, r3), (c1, lv)][cluster];
        let mut x = 0;
        let mut put = |v: u32, n: u32| {
            for i in (0..n).rev() {
                m.set(x, y, v >> i & 1 == 1);
                x += 1;
            }
        };
        put(START, 17);
        put(table[cluster][(base + left) as usize], 17);
        for v in &w[y * columns..(y + 1) * columns] {
            put(table[cluster][*v as usize], 17);
        }
        put(table[cluster][(base + right) as usize], 17);
        put(STOP, 18);
    }
    Ok(m)
}
