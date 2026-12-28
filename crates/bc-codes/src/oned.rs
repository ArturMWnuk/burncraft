//! Kody 1D: Code 128, GS1-128, Code 39, Code 93, EAN, UPC, ITF, Codabar.

use crate::{data, gs1, CodeError, Symbol};

/// Szerokość szerokiego elementu w Code 39, ITF i Codabar.
const WIDE: f64 = 3.0;

fn digits(d: &str, what: &str) -> Result<Vec<u32>, CodeError> {
    match d.chars().map(|c| c.to_digit(10)).collect() {
        Some(v) => Ok(v),
        None => data(format!("{what}: tylko cyfry")),
    }
}

fn widths(s: &str) -> impl Iterator<Item = f64> + '_ {
    s.bytes().map(|b| f64::from(b - b'0'))
}

/// Kolejne moduły → szerokości na przemian; zaczyna się od paska.
fn runs(bits: &[bool]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut last = false;
    for &b in bits {
        if b == last {
            *out.last_mut().expect("pierwszy moduł to pasek") += 1.0;
        } else {
            out.push(1.0);
            last = b;
        }
    }
    if !last {
        out.pop();
    }
    out
}

fn push_bits(bits: &mut Vec<bool>, v: u32, n: u32) {
    bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
}

// ---------- Code 128 ----------

const C128: [&str; 107] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212",
    "221213", "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221",
    "223211", "221132", "221231", "213212", "223112", "312131", "311222", "321122", "321221",
    "312212", "322112", "322211", "212123", "212321", "232121", "111323", "131123", "131321",
    "112313", "132113", "132311", "211313", "231113", "231311", "112133", "112331", "132131",
    "113123", "113321", "133121", "313121", "211331", "231131", "213113", "213311", "213131",
    "311123", "311321", "331121", "312113", "312311", "332111", "314111", "221411", "431111",
    "111224", "111422", "121124", "121421", "141122", "141221", "112214", "112412", "122114",
    "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111", "111242",
    "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311",
    "113141", "114131", "311141", "411131", "211412", "211214", "211232", "2331112",
];

const FNC1: u32 = 102;

#[derive(Clone, Copy, PartialEq)]
enum Set {
    A,
    B,
    C,
}

impl Set {
    fn start(self) -> u32 {
        match self {
            Set::A => 103,
            Set::B => 104,
            Set::C => 105,
        }
    }

    fn switch(self) -> u32 {
        match self {
            Set::A => 101,
            Set::B => 100,
            Set::C => 99,
        }
    }
}

/// `None` w treści = FNC1.
fn code128_words(d: &[Option<u8>]) -> Vec<u32> {
    let digits_at = |i: usize| {
        d[i..]
            .iter()
            .take_while(|c| c.is_some_and(|c| c.is_ascii_digit()))
            .count()
    };
    let letter_set = |i: usize| {
        // pierwszy znak, który jest tylko w jednym z zestawów A i B
        d[i..]
            .iter()
            .flatten()
            .find_map(|c| match c {
                0..=31 => Some(Set::A),
                96..=127 => Some(Set::B),
                _ => None,
            })
            .unwrap_or(Set::B)
    };
    let mut out = Vec::new();
    let mut set: Option<Set> = None;
    let mut i = 0;
    while i < d.len() {
        // FNC1 nie zmienia zestawu, więc liczymy cyfry za nim
        let from = if d[i].is_none() { i + 1 } else { i };
        let n = if from < d.len() { digits_at(from) } else { 0 };
        let at_edge = i == 0 || from + n == d.len();
        let pairs = (n >= if at_edge { 4 } else { 6 } && n.is_multiple_of(2))
            || (n == 2 && i == 0 && d.len() == 2);
        let stay = set == Some(Set::C) && (n >= 2 || d[i].is_none());
        let want = if stay || pairs {
            Set::C
        } else {
            match (set, d[i]) {
                (Some(Set::A), Some(c)) if c < 96 => Set::A,
                (Some(Set::B), Some(c)) if c >= 32 => Set::B,
                (Some(s @ (Set::A | Set::B)), None) => s,
                _ => letter_set(i),
            }
        };
        if set != Some(want) {
            out.push(if set.is_none() {
                want.start()
            } else {
                want.switch()
            });
            set = Some(want);
        }
        match (want, d[i]) {
            (_, None) => out.push(FNC1),
            (Set::C, Some(c)) => {
                let next = d[i + 1].expect("para cyfr");
                out.push(u32::from(c - b'0') * 10 + u32::from(next - b'0'));
                i += 1;
            }
            (Set::A, Some(c)) if c < 32 => out.push(u32::from(c) + 64),
            (_, Some(c)) => out.push(u32::from(c) - 32),
        }
        i += 1;
    }
    out
}

fn code128_bars(d: &[Option<u8>]) -> Symbol {
    let mut words = code128_words(d);
    let sum = words[0]
        + words[1..]
            .iter()
            .enumerate()
            .map(|(i, w)| (i as u32 + 1) * w)
            .sum::<u32>();
    words.push(sum % 103);
    words.push(106);
    Symbol::Bars(
        words
            .iter()
            .flat_map(|w| widths(C128[*w as usize]))
            .collect(),
    )
}

pub fn code128(d: &str) -> Result<Symbol, CodeError> {
    if !d.is_ascii() {
        return data("Code 128: tylko znaki ASCII (bez polskich liter)");
    }
    Ok(code128_bars(&d.bytes().map(Some).collect::<Vec<_>>()))
}

pub fn gs1_128(g: &gs1::Elements) -> Result<Symbol, CodeError> {
    let chars = g.chars();
    // granica normy: 48 znaków danych razem z separatorami
    if chars.len() - 1 > 48 {
        return data("GS1-128: najwyżej 48 znaków — użyj GS1 DataMatrix");
    }
    Ok(code128_bars(&chars))
}

// ---------- Code 39 ----------

const C39: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
const C39_BITS: [u32; 43] = [
    0x034, 0x121, 0x061, 0x160, 0x031, 0x130, 0x070, 0x025, 0x124, 0x064, 0x109, 0x049, 0x148,
    0x019, 0x118, 0x058, 0x00D, 0x10C, 0x04C, 0x01C, 0x103, 0x043, 0x142, 0x013, 0x112, 0x052,
    0x007, 0x106, 0x046, 0x016, 0x181, 0x0C1, 0x1C0, 0x091, 0x190, 0x0D0, 0x085, 0x184, 0x0C4,
    0x0A8, 0x0A2, 0x08A, 0x02A,
];
const C39_STAR: u32 = 0x094;

/// Szerokie i wąskie elementy z bitów (najstarszy pierwszy).
fn wide(out: &mut Vec<f64>, bits: u32, n: u32) {
    out.extend(
        (0..n)
            .rev()
            .map(|i| if bits >> i & 1 == 1 { WIDE } else { 1.0 }),
    );
}

pub fn code39(d: &str, check: bool) -> Result<(Symbol, String), CodeError> {
    let Some(mut v) = d.chars().map(|c| C39.find(c)).collect::<Option<Vec<_>>>() else {
        return data("Code 39: tylko cyfry, wielkie litery A–Z, spacja i znaki - . $ / + %");
    };
    let mut text = d.to_string();
    if check {
        let c = v.iter().sum::<usize>() % 43;
        v.push(c);
        text.push(C39.as_bytes()[c] as char);
    }
    let mut out = Vec::new();
    wide(&mut out, C39_STAR, 9);
    for i in v {
        out.push(1.0);
        wide(&mut out, C39_BITS[i], 9);
    }
    out.push(1.0);
    wide(&mut out, C39_STAR, 9);
    Ok((Symbol::Bars(out), text))
}

// ---------- Code 93 ----------

/// Ostatnie cztery to znaki przedłużające ($), (%), (/), (+).
const C93: &[u8; 47] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%abcd";
const C93_BITS: [u32; 47] = [
    0x114, 0x148, 0x144, 0x142, 0x128, 0x124, 0x122, 0x150, 0x112, 0x10A, 0x1A8, 0x1A4, 0x1A2,
    0x194, 0x192, 0x18A, 0x168, 0x164, 0x162, 0x134, 0x11A, 0x158, 0x14C, 0x146, 0x12C, 0x116,
    0x1B4, 0x1B2, 0x1AC, 0x1A6, 0x196, 0x19A, 0x16C, 0x166, 0x136, 0x13A, 0x12E, 0x1D4, 0x1D2,
    0x1CA, 0x16E, 0x176, 0x1AE, 0x126, 0x1DA, 0x1D6, 0x132,
];
const C93_STAR: u32 = 0x15E;

fn code93_pair(c: u8) -> (Option<u8>, u8) {
    match c {
        0 => (Some(b'b'), b'U'),
        1..=26 => (Some(b'a'), b'A' + c - 1),
        27..=31 => (Some(b'b'), b'A' + c - 27),
        b' ' | b'$' | b'%' | b'+' | b'-' | b'.' | b'/' | b'0'..=b'9' | b'A'..=b'Z' => (None, c),
        b'!'..=b',' => (Some(b'c'), b'A' + c - b'!'),
        b':' => (Some(b'c'), b'Z'),
        b';'..=b'?' => (Some(b'b'), b'F' + c - b';'),
        b'@' => (Some(b'b'), b'V'),
        b'['..=b'_' => (Some(b'b'), b'K' + c - b'['),
        b'`' => (Some(b'b'), b'W'),
        b'a'..=b'z' => (Some(b'd'), b'A' + c - b'a'),
        _ => (Some(b'b'), b'P' + c - b'{'),
    }
}

pub fn code93(d: &str) -> Result<Symbol, CodeError> {
    if !d.is_ascii() {
        return data("Code 93: tylko znaki ASCII (bez polskich liter)");
    }
    let at = |c: u8| C93.iter().position(|x| *x == c).expect("znak Code 93");
    let mut v = Vec::new();
    for c in d.bytes() {
        let (shift, c) = code93_pair(c);
        v.extend(shift.map(at));
        v.push(at(c));
    }
    for limit in [20, 15] {
        let sum: usize = v
            .iter()
            .rev()
            .enumerate()
            .map(|(i, x)| (i % limit + 1) * x)
            .sum();
        v.push(sum % 47);
    }
    let mut bits = Vec::new();
    push_bits(&mut bits, C93_STAR, 9);
    for i in v {
        push_bits(&mut bits, C93_BITS[i], 9);
    }
    push_bits(&mut bits, C93_STAR, 9);
    bits.push(true);
    Ok(Symbol::Bars(runs(&bits)))
}

// ---------- EAN i UPC ----------

const EAN: [&str; 10] = [
    "3211", "2221", "2122", "1411", "1132", "1231", "1114", "1312", "1213", "3112",
];
/// Które z cyfr 2–7 są w zestawie G (bit 5 = pierwsza).
const EAN13_SETS: [u32; 10] = [0x00, 0x0B, 0x0D, 0x0E, 0x13, 0x19, 0x1C, 0x15, 0x16, 0x1A];

/// Cyfra kontrolna GS1: wagi 3 i 1 od prawej.
pub fn mod10(d: &[u32]) -> u32 {
    let sum: u32 = d
        .iter()
        .rev()
        .enumerate()
        .map(|(i, x)| x * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    (10 - sum % 10) % 10
}

/// Cyfry z dopisaną albo sprawdzoną cyfrą kontrolną; `n` = długość pełna.
fn checked(d: &str, n: usize, name: &str) -> Result<Vec<u32>, CodeError> {
    let mut v = digits(d, name)?;
    if v.len() + 1 == n {
        v.push(mod10(&v));
        Ok(v)
    } else if v.len() == n {
        let want = mod10(&v[..n - 1]);
        if v[n - 1] != want {
            return data(format!(
                "{name}: zła cyfra kontrolna {} (powinna być {want})",
                v[n - 1]
            ));
        }
        Ok(v)
    } else {
        data(format!(
            "{name}: potrzeba {} albo {n} cyfr, jest {}",
            n - 1,
            v.len()
        ))
    }
}

fn to_text(v: &[u32]) -> String {
    v.iter().map(|d| char::from(b'0' + *d as u8)).collect()
}

fn ean_digit(out: &mut Vec<f64>, d: u32, reversed: bool) {
    let w: Vec<f64> = widths(EAN[d as usize]).collect();
    if reversed {
        out.extend(w.iter().rev());
    } else {
        out.extend(w);
    }
}

fn ean_two_sides(v: &[u32], sets: u32) -> Symbol {
    let half = v.len() / 2;
    let mut out = vec![1.0; 3];
    for (i, d) in v[..half].iter().enumerate() {
        ean_digit(&mut out, *d, sets >> (half - 1 - i) & 1 == 1);
    }
    out.extend([1.0; 5]);
    for d in &v[half..] {
        ean_digit(&mut out, *d, false);
    }
    out.extend([1.0; 3]);
    Symbol::Bars(out)
}

pub fn ean8(d: &str) -> Result<(Symbol, String), CodeError> {
    let v = checked(d, 8, "EAN-8")?;
    Ok((ean_two_sides(&v, 0), to_text(&v)))
}

pub fn ean13(d: &str) -> Result<(Symbol, String), CodeError> {
    let v = checked(d, 13, "EAN-13")?;
    Ok((
        ean_two_sides(&v[1..], EAN13_SETS[v[0] as usize]),
        to_text(&v),
    ))
}

pub fn upc_a(d: &str) -> Result<(Symbol, String), CodeError> {
    let v = checked(d, 12, "UPC-A")?;
    Ok((ean_two_sides(&v, 0), to_text(&v)))
}

/// Zestawy cyfr UPC-E wg cyfry kontrolnej (system 0; system 1 to dopełnienie).
const UPCE_SETS: [u32; 10] = [0x38, 0x34, 0x32, 0x31, 0x2C, 0x26, 0x23, 0x2A, 0x29, 0x25];

pub fn upc_e(d: &str) -> Result<(Symbol, String), CodeError> {
    let mut v = digits(d, "UPC-E")?;
    if v.len() == 6 {
        v.insert(0, 0);
    }
    if !(7..=8).contains(&v.len()) {
        return data(format!(
            "UPC-E: potrzeba 6, 7 albo 8 cyfr, jest {}",
            v.len()
        ));
    }
    if v[0] > 1 {
        return data("UPC-E: pierwsza cyfra (system) to 0 albo 1");
    }
    // cyfra kontrolna pochodzi z pełnego numeru UPC-A
    let x = &v[1..7];
    let full: Vec<u32> = match x[5] {
        n @ 0..=2 => vec![v[0], x[0], x[1], n, 0, 0, 0, 0, x[2], x[3], x[4]],
        3 => vec![v[0], x[0], x[1], x[2], 0, 0, 0, 0, 0, x[3], x[4]],
        4 => vec![v[0], x[0], x[1], x[2], x[3], 0, 0, 0, 0, 0, x[4]],
        n => vec![v[0], x[0], x[1], x[2], x[3], x[4], 0, 0, 0, 0, n],
    };
    let check = mod10(&full);
    match v.get(7) {
        Some(c) if *c != check => {
            return data(format!(
                "UPC-E: zła cyfra kontrolna {c} (powinna być {check})"
            ))
        }
        Some(_) => {}
        None => v.push(check),
    }
    let sets = UPCE_SETS[check as usize] ^ if v[0] == 1 { 0x3F } else { 0 };
    let mut out = vec![1.0; 3];
    for (i, d) in v[1..7].iter().enumerate() {
        ean_digit(&mut out, *d, sets >> (5 - i) & 1 == 1);
    }
    out.extend([1.0; 6]);
    Ok((Symbol::Bars(out), to_text(&v)))
}

// ---------- ITF ----------

const ITF: [u32; 10] = [
    0b00110, 0b10001, 0b01001, 0b11000, 0b00101, 0b10100, 0b01100, 0b00011, 0b10010, 0b01010,
];

pub fn itf(d: &str, check: bool) -> Result<(Symbol, String), CodeError> {
    let mut v = digits(d, "ITF")?;
    if check {
        v.push(mod10(&v));
    }
    if v.len() % 2 == 1 {
        return data(
            "ITF: liczba cyfr (razem z kontrolną) musi być parzysta — dopisz 0 na początku",
        );
    }
    let mut out = vec![1.0; 4];
    for p in v.chunks(2) {
        for i in (0..5).rev() {
            for d in p {
                out.push(if ITF[*d as usize] >> i & 1 == 1 {
                    WIDE
                } else {
                    1.0
                });
            }
        }
    }
    out.extend([WIDE, 1.0, 1.0]);
    Ok((Symbol::Bars(out), to_text(&v)))
}

// ---------- Codabar ----------

const CODABAR: &str = "0123456789-$:/.+ABCD";
const CODABAR_BITS: [u32; 20] = [
    0x003, 0x006, 0x009, 0x060, 0x012, 0x042, 0x021, 0x024, 0x030, 0x048, 0x00C, 0x018, 0x045,
    0x051, 0x054, 0x015, 0x01A, 0x029, 0x00B, 0x00E,
];

pub fn codabar(d: &str, check: bool) -> Result<(Symbol, String), CodeError> {
    let frame = |c: char| ('A'..='D').contains(&c.to_ascii_uppercase());
    let (first, last) = (d.chars().next(), d.chars().last());
    let own = d.len() >= 2 && first.is_some_and(frame) && last.is_some_and(frame);
    let mut text = if own {
        d.to_ascii_uppercase()
    } else {
        format!("A{d}A")
    };
    let inner = &text[1..text.len() - 1];
    if inner.is_empty() || !inner.chars().all(|c| CODABAR[..16].contains(c)) {
        return data(
            "Codabar: cyfry i znaki - $ : / . + (na początku i końcu może stać A, B, C albo D)",
        );
    }
    let value = |c: char| CODABAR.find(c).expect("sprawdzony");
    if check {
        let c = (16 - text.chars().map(value).sum::<usize>() % 16) % 16;
        text.insert(text.len() - 1, CODABAR.as_bytes()[c] as char);
    }
    let mut out = Vec::new();
    for c in text.chars() {
        if !out.is_empty() {
            out.push(1.0);
        }
        wide(&mut out, CODABAR_BITS[value(c)], 7);
    }
    Ok((Symbol::Bars(out), text))
}
